//! Normalising the working-tree side the way git's clean filter would.

use std::path::Path;

use gix::attrs::StateRef;
use gix::bstr::ByteSlice;
use gix::filter::plumbing::pipeline::convert::ToGitOutcome;

use crate::error::{Error, Result};

/// A to-git conversion pipeline that owns everything it needs.
pub(crate) struct Filter {
    pipeline: gix::filter::plumbing::Pipeline,
    /// The attributes stack, which resolves `.gitattributes` per directory.
    stack: gix::worktree::Stack,
    /// Needed by the `text=auto` rule, which asks whether the path is already
    /// known to the index before deciding to convert it.
    index: gix::worktree::Index,
    objects: gix::OdbHandle,
    /// Whether Git LFS is configured. Its stored blob is a pointer rather than
    /// the content, and this pipeline never runs it.
    lfs: bool,
}

/// `working-tree-encoding` labels v1.2.3 decoded through the web's encoding
/// labels and `gix` does not resolve, each with the `gix` name of the same table.
const ALIASES: [(&str, &str); 2] = [("koi8", "KOI8-R"), ("ks_c_5601-1987", "CP949")];

/// The attributes `gix-filter` reads, which keeps its own list private.
const CONVERTING: [&str; 6] = [
    "crlf",
    "ident",
    "filter",
    "eol",
    "text",
    "working-tree-encoding",
];

/// The matched attributes as one attributes line for every path, with an
/// aliased `working-tree-encoding` label swapped for its `gix` name, or `None`
/// when the label is not one of [`ALIASES`].
fn rewritten(attrs: &gix::attrs::search::Outcome) -> Option<Vec<u8>> {
    let mut line = b"*".to_vec();
    let mut swapped = false;
    for found in attrs.iter_selected() {
        let name = found.assignment.name.as_str();
        match found.assignment.state {
            StateRef::Set => line.extend_from_slice(format!(" {name}").as_bytes()),
            StateRef::Unset => line.extend_from_slice(format!(" -{name}").as_bytes()),
            StateRef::Value(value) => {
                let mut value = value.as_bstr();
                if name == "working-tree-encoding" {
                    let (_, to) = ALIASES
                        .iter()
                        .find(|(label, _)| value.eq_ignore_ascii_case(label.as_bytes()))?;
                    value = to.as_bytes().as_bstr();
                    swapped = true;
                }
                line.extend_from_slice(format!(" {name}=").as_bytes());
                line.extend_from_slice(value);
            }
            StateRef::Unspecified => {}
        }
    }
    swapped.then_some(line)
}

/// A path's `diff` attribute.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Diff {
    /// `diff`: diff it as text.
    Set,
    /// `-diff`, or `binary`: never as text.
    Unset,
    /// `diff=<driver>`: as the driver's config says.
    Driver(String),
}

impl Filter {
    /// Assemble a pipeline from the repository's configuration and attributes.
    ///
    /// Depends on: `Pipeline::options` listing the configured drivers, so they
    /// can be dropped and none is run; `CrlfRoundTripCheck::Skip` converting
    /// without git's round-trip check; and `attributes_only` with
    /// `WorktreeThenIdMapping` reading a `.gitattributes` from the worktree
    /// before the index.
    pub(crate) fn new(repo: &gix::Repository) -> Result<Self> {
        let index = repo.index_or_empty().map_err(Error::filter_setup)?;
        let stack = repo
            .attributes_only(
                &index,
                gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping,
            )
            .map_err(Error::filter_setup)?
            .detach();

        let mut options = gix::filter::Pipeline::options(repo).map_err(Error::filter_setup)?;
        // See the module header. Both of these are rulings, not oversights. The
        // drivers are never run; LFS is only recognised.
        let lfs = std::mem::take(&mut options.drivers).iter().any(|driver| {
            driver.name == "lfs" && (driver.clean.is_some() || driver.process.is_some())
        });
        options.crlf_roundtrip_check = gix::filter::plumbing::pipeline::CrlfRoundTripCheck::Skip;

        let pipeline = gix::filter::plumbing::Pipeline::new(
            repo.command_context().map_err(Error::filter_setup)?,
            repo.object_hash(),
            options,
        );

        Ok(Filter {
            pipeline,
            stack,
            index,
            objects: repo.objects.clone(),
            lfs,
        })
    }

    /// What `rela_path`'s attributes say about diffing it, if anything, and
    /// whether Git LFS stores it as a pointer.
    ///
    /// Depends on: `at_path` matching attributes as `git check-attr` does.
    pub(crate) fn diff_attribute(&mut self, rela_path: &str) -> Result<(Option<Diff>, bool)> {
        let Filter {
            stack,
            objects,
            lfs,
            ..
        } = self;
        let names: &[&str] = if !*lfs {
            &["diff"]
        } else {
            &["diff", "filter"]
        };
        let mut outcome = stack.selected_attribute_matches(names.iter().copied());
        let entry = stack
            .at_path(Path::new(rela_path), None, &*objects)
            .map_err(|source| Error::filter(rela_path, source))?;
        entry.matching_attributes(&mut outcome);
        let (mut diff, mut cleaned) = (None, false);
        for found in outcome.iter_selected() {
            match (found.assignment.name.as_str(), found.assignment.state) {
                ("filter", gix::attrs::StateRef::Value(name)) => cleaned = name.as_bstr() == "lfs",
                ("diff", gix::attrs::StateRef::Unset) => diff = Some(Diff::Unset),
                ("diff", gix::attrs::StateRef::Set) => diff = Some(Diff::Set),
                ("diff", gix::attrs::StateRef::Value(name)) => {
                    diff = Some(Diff::Driver(name.as_bstr().to_string()));
                }
                _ => {}
            }
        }
        Ok((diff, cleaned))
    }

    /// Whether `rela_path`'s `working-tree-encoding` names an encoding `gix`
    /// cannot resolve, which fails `gix`'s own conversion.
    ///
    /// Depends on: `Encoding::for_label` resolving exactly the labels the
    /// pipeline's own conversion resolves.
    pub(crate) fn unresolved_at(
        &mut self,
        rela_path: &gix::bstr::BStr,
        mode: gix::index::entry::Mode,
    ) -> bool {
        let Filter { stack, objects, .. } = self;
        let mut outcome = stack.selected_attribute_matches(["working-tree-encoding"]);
        let Ok(platform) = stack.at_entry(rela_path, Some(mode), &*objects) else {
            return false;
        };
        platform.matching_attributes(&mut outcome);
        outcome.iter_selected().any(|found| {
            matches!(found.assignment.state, StateRef::Value(label)
                if gix::filter::plumbing::encoding::Encoding::for_label(label.as_bstr().as_bytes()).is_none())
        })
    }

    /// What decides how git stores `path`, as one number: two that are equal
    /// store the same bytes the same way under one configuration.
    pub(crate) fn storing(&mut self, path: &Path) -> Result<u64> {
        use std::hash::{Hash, Hasher};
        let mut outcome = self.stack.selected_attribute_matches(CONVERTING);
        self.stack
            .at_path(path, None, &self.objects)
            .map_err(|source| Error::filter(&path.to_string_lossy(), source))?
            .matching_attributes(&mut outcome);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for found in outcome.iter_selected() {
            found.assignment.name.as_str().hash(&mut hasher);
            match found.assignment.state {
                StateRef::Set => 0u8.hash(&mut hasher),
                StateRef::Unset => 1u8.hash(&mut hasher),
                StateRef::Unspecified => 2u8.hash(&mut hasher),
                StateRef::Value(value) => {
                    3u8.hash(&mut hasher);
                    value.as_bstr().hash(&mut hasher);
                }
            }
        }
        Ok(hasher.finish())
    }

    /// The id git would store the file at `full`, named `path` in the tree,
    /// under, or `None` when it cannot be read or converted. A file nothing
    /// converts is hashed as it is read, so its size costs no memory.
    ///
    /// Depends on: `convert_to_git` handing back a reader it has not read from
    /// when nothing applies.
    pub(crate) fn object_id(&mut self, path: &Path, full: &Path) -> Option<gix::ObjectId> {
        let hash = self.index.object_hash();
        let open = || std::fs::File::open(full).ok();
        if let Ok(converted) = self.convert_once(path, open()?, None) {
            return converted_id(hash, converted);
        }
        let aliased = self.aliased(path).ok()??;
        let converted = self.convert_once(path, open()?, Some(&aliased)).ok()?;
        converted_id(hash, converted)
    }

    /// `content`, as git would store it for `rela_path`.
    ///
    /// Depends on: the pipeline's `convert_to_git` applying the attributes in
    /// [`CONVERTING`] as git's clean side does, and that list matching the one
    /// `gix-filter` keeps private.
    pub(crate) fn convert_to_git(&mut self, rela_path: &str, content: Vec<u8>) -> Result<Vec<u8>> {
        let path = Path::new(rela_path);
        let refused = match self.convert_once(path, content.as_slice(), None) {
            Ok(converted) => {
                let converted = read_converted(rela_path, converted)?;
                return Ok(converted.unwrap_or(content));
            }
            Err(refused) => refused,
        };
        // `gix` refuses the label, so the same attributes are given again
        // under the name of the table v1.2.3 decoded it with.
        let Some(aliased) = self.aliased(path)? else {
            return Err(refused);
        };
        let converted = self.convert_once(path, content.as_slice(), Some(&aliased))?;
        Ok(read_converted(rela_path, converted)?.unwrap_or(content))
    }

    /// `path`'s attributes as one line for every path, with its label
    /// swapped, or `None` when its label is not one of [`ALIASES`].
    fn aliased(&mut self, path: &Path) -> Result<Option<gix::attrs::Search>> {
        let failed = |source| Error::filter(&path.to_string_lossy(), source);
        let mut outcome = self.stack.selected_attribute_matches(CONVERTING);
        self.stack
            .at_path(path, None, &self.objects)
            .map_err(failed)?
            .matching_attributes(&mut outcome);
        let Some(line) = rewritten(&outcome) else {
            return Ok(None);
        };
        let mut collection = self.stack.attributes_collection().clone();
        let mut search = gix::attrs::Search::default();
        search
            .add_patterns_buffer(&line, "aliased".into(), None, &mut collection, false)
            .map_err(failed)?;
        Ok(Some(search))
    }

    /// One pass through the pipeline. With `aliased`, the path's attributes are taken from it instead.
    fn convert_once<R: std::io::Read>(
        &mut self,
        path: &Path,
        content: R,
        aliased: Option<&gix::attrs::Search>,
    ) -> Result<ToGitOutcome<'_, R>> {
        // Destructured so the three fields borrow separately: the stack is
        // mutated by the lookup, the pipeline by the conversion, and the closure
        // below reads the other two.
        let Filter {
            pipeline,
            stack,
            index,
            objects,
            ..
        } = self;

        let entry = stack
            .at_path(path, None, &*objects)
            .map_err(|source| Error::filter(&path.to_string_lossy(), source))?;

        pipeline
            .convert_to_git(
                content,
                path,
                &mut |path, attrs| {
                    entry.matching_attributes(attrs);
                    if let Some(search) = aliased {
                        attrs.reset();
                        search.pattern_matching_relative_path(
                            path,
                            gix::glob::pattern::Case::Sensitive,
                            None,
                            attrs,
                        );
                    }
                },
                &mut |buf| {
                    // `text=auto` converts a file that git already tracks and
                    // leaves an untracked one alone, so the rule needs to know
                    // whether the index names this path.
                    //
                    // `path` came from git's own bytes, so this cannot fail.
                    let Ok(path) = gix::path::into_bstr(path) else {
                        return Ok(None);
                    };
                    let unix = gix::path::to_unix_separators_on_windows(path);
                    let Some(entry) = index.entry_by_path(unix.as_ref()) else {
                        return Ok(None);
                    };
                    use gix::prelude::Find;
                    let object = objects.try_find(&entry.id, buf)?;
                    Ok(object
                        .filter(|object| object.kind == gix::object::Kind::Blob)
                        .map(|_| ()))
                },
            )
            .map_err(|source| Error::filter(&path.to_string_lossy(), source))
    }
}

/// The blob id of what the pipeline made of a file, or `None` when it cannot be
/// read.
fn converted_id(
    hash: gix::hash::Kind,
    outcome: ToGitOutcome<'_, std::fs::File>,
) -> Option<gix::ObjectId> {
    let blob = gix::object::Kind::Blob;
    match outcome {
        ToGitOutcome::Unchanged(mut file) => {
            let len = file.metadata().ok()?.len();
            gix::objs::compute_stream_hash(
                hash,
                blob,
                &mut file,
                len,
                &mut gix::progress::Discard,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .ok()
        }
        ToGitOutcome::Buffer(bytes) => gix::objs::compute_hash(hash, blob, bytes).ok(),
        // A driver's, and the pipeline has none.
        ToGitOutcome::Process(_) => None,
    }
}

/// What the pipeline made of `rela_path`, or `None` when nothing applied.
fn read_converted<R: std::io::Read>(
    rela_path: &str,
    outcome: ToGitOutcome<'_, R>,
) -> Result<Option<Vec<u8>>> {
    match outcome {
        ToGitOutcome::Unchanged(_) => Ok(None),
        ToGitOutcome::Buffer(bytes) => Ok(Some(bytes.to_vec())),
        mut other => {
            use std::io::Read;
            let mut converted = Vec::new();
            other
                .read_to_end(&mut converted)
                .map_err(|source| Error::filter(rela_path, source))?;
            Ok(Some(converted))
        }
    }
}

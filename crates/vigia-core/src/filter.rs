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

    /// The tracked files whose `working-tree-encoding` names an encoding `gix`
    /// cannot resolve, which fail `gix`'s own status walk. One attribute lookup
    /// per index entry.
    pub(crate) fn unresolved(&mut self) -> Vec<gix::bstr::BString> {
        use gix::index::entry::{Flags, Mode};
        let Filter {
            stack,
            index,
            objects,
            ..
        } = self;
        let mut outcome = stack.selected_attribute_matches(["working-tree-encoding"]);
        let mut found = Vec::new();
        for entry in index.entries() {
            // What `gix` never converts: a conflict, a link, a submodule, an
            // entry with no content yet, and one kept out of the worktree.
            if entry.stage_raw() != 0
                || !matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE)
                || entry
                    .flags
                    .intersects(Flags::INTENT_TO_ADD | Flags::SKIP_WORKTREE)
            {
                continue;
            }
            let path = entry.path(index);
            let Ok(platform) = stack.at_entry(path, Some(entry.mode), &*objects) else {
                continue;
            };
            platform.matching_attributes(&mut outcome);
            let unresolved = outcome.iter_selected().any(|found| {
                matches!(found.assignment.state, StateRef::Value(label)
                    if gix::filter::plumbing::encoding::Encoding::for_label(label.as_bstr().as_bytes()).is_none())
            });
            if unresolved {
                found.push(path.to_owned());
            }
        }
        found
    }

    /// `content`, as git would store it for `rela_path`.
    pub(crate) fn convert_to_git(&mut self, rela_path: &str, content: Vec<u8>) -> Result<Vec<u8>> {
        let refused = match self.convert_once(rela_path, &content, None) {
            Ok(converted) => return Ok(converted.unwrap_or(content)),
            Err(refused) => refused,
        };
        // `gix` refuses the label, so the same attributes are given again
        // under the name of the table v1.2.3 decoded it with.
        let Some(aliased) = self.aliased(rela_path)? else {
            return Err(refused);
        };
        Ok(self
            .convert_once(rela_path, &content, Some(&aliased))?
            .unwrap_or(content))
    }

    /// `rela_path`'s attributes as one line for every path, with its label
    /// swapped, or `None` when its label is not one of [`ALIASES`].
    fn aliased(&mut self, rela_path: &str) -> Result<Option<gix::attrs::Search>> {
        let mut outcome = self.stack.selected_attribute_matches(CONVERTING);
        self.stack
            .at_path(Path::new(rela_path), None, &self.objects)
            .map_err(|source| Error::filter(rela_path, source))?
            .matching_attributes(&mut outcome);
        let Some(line) = rewritten(&outcome) else {
            return Ok(None);
        };
        let mut collection = self.stack.attributes_collection().clone();
        let mut search = gix::attrs::Search::default();
        search
            .add_patterns_buffer(&line, "aliased".into(), None, &mut collection, false)
            .map_err(|source| Error::filter(rela_path, source))?;
        Ok(Some(search))
    }

    /// One pass through the pipeline, `None` when nothing applied. With
    /// `aliased`, the path's attributes are taken from it instead.
    fn convert_once(
        &mut self,
        rela_path: &str,
        content: &[u8],
        aliased: Option<&gix::attrs::Search>,
    ) -> Result<Option<Vec<u8>>> {
        let path = Path::new(rela_path);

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
            .map_err(|source| Error::filter(rela_path, source))?;

        let outcome = pipeline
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
                    // `path` came from a `&str`, so this cannot fail.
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
            .map_err(|source| Error::filter(rela_path, source))?;

        match outcome {
            ToGitOutcome::Unchanged(_) => Ok(None),
            other => {
                use std::io::Read;
                let mut converted = Vec::with_capacity(content.len());
                let mut reader = other;
                reader
                    .read_to_end(&mut converted)
                    .map_err(|source| Error::filter(rela_path, source))?;
                Ok(Some(converted))
            }
        }
    }
}

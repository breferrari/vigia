import sys
# argv: writer delay ms, reader delay ms, "forget" to skip the join macOS does
w,r=sys.argv[1:3]
p='crates/vigia-core/src/session.rs'; s=open(p,encoding='utf8',newline='').read()
def one(s,o,n):
    assert s.count(o)==1,(s.count(o),o); return s.replace(o,n)
s=one(s,"    steadily(done, || fs::rename(&tmp, done)).map_err(","    if dir.ends_with(SERVERS_DIR) { std::thread::sleep(Duration::from_millis(%s)); }\n    steadily(done, || fs::rename(&tmp, done)).map_err("%w)
a=s.index("fn listed(&self) -> Vec<(PathBuf, String)>")
h,t=s[:a],s[a:]
t=t.replace("        entries\n","        let entries: Vec<_> = entries.collect(); std::thread::sleep(Duration::from_millis(%s)); entries.into_iter()\n"%r,1)
assert "from_millis(%s)"%r in t
open(p,'w',encoding='utf8',newline='').write(h+t)
if "forget" in sys.argv:
    p='crates/vigia/src/mcp.rs'; s=open(p,encoding='utf8').read()
    m="            place = Some((file, watch, bell));\n        }\n    }\n"
    open(p,'w',encoding='utf8').write(one(s,m,m+"    std::mem::forget(place);\n"))

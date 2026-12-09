"""Cross-check the Rust `mfl` binary against the Python app and independent readers.

Usage (from the repo root, after `cargo build --release`):
    python rust/mfl-core/tests/crosscheck.py

Uses PyMuPDF and pypdf (independent PDF readers) and the Python app's own code
(features/*) as the reference. Exits 1 if any check fails.
Set MFL_BIN to test another binary. Real-world PDFs found on the machine are
used when present; generated PDFs always are.
"""
import json, os, subprocess, sys, glob, shutil, zipfile, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
sys.path.insert(0, REPO)
EXE = ".exe" if os.name == "nt" else ""
B = os.environ.get("MFL_BIN") or os.path.join(HERE, "..", "target", "release", "mfl" + EXE)
ROOT = tempfile.mkdtemp(prefix="mfl_crosscheck_")
fails = []

# ── PDF ─────────────────────────────────────────────────────────────────────
import pymupdf, pypdf
W = os.path.join(ROOT, "pdf"); os.makedirs(W)
def mfl(*a):
    p=subprocess.run([B,*map(str,a)],capture_output=True,text=True,encoding="utf-8")
    try: return json.loads(p.stdout)
    except Exception: return {"ok":False,"error":"NO JSON: "+p.stdout+p.stderr}
def check(name, cond, extra=""):
    print(("PASS " if cond else "FAIL ")+name, extra if not cond else "")
    if not cond: fails.append(name)
def sig(path):
    d=pymupdf.open(path)
    s=[(p.get_text().strip()[:200], tuple(round(x) for x in p.rect), p.rotation, len(p.get_images())) for p in d]
    d.close(); return s

# --- test inputs ---
real = [f for f in glob.glob("/usr/share/texmf/doc/fonts/*/*-info.pdf")[:3] + ["/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/qoi-0.4.1/doc/qoi-specification.pdf",
        "/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/zlib-rs-0.6.9/src/deflate/test-data/paper-100k.pdf",
        "/usr/share/texmf/doc/fonts/tex-gyre/qtm-info.pdf", "/usr/share/texmf/doc/fonts/lm/lm-info.pdf",
        "/mnt/skills/examples/theme-factory/theme-showcase.pdf"] if os.path.exists(f)]
def gen(path, n, objstm=False, **kw):
    d=pymupdf.open()
    for i in range(n):
        pg=d.new_page(width=595 if i%2 else 400, height=842)
        pg.insert_text((50,80), f"{os.path.basename(path)} page {i+1}")
        if i==1: pg.set_rotation(90)
        if i==2: pg.insert_image(pymupdf.Rect(50,100,250,300), pixmap=pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0,0,64,64), 0))
    d.set_toc([[1,"Start",1],[1,"End",n]]); d.set_metadata({"title":"Gen","author":"Bob"})
    d.save(path, garbage=3, deflate=True, use_objstms=1 if objstm else 0, **kw); d.close(); return path
g1=gen(f"{W}/gen.pdf",6); g2=gen(f"{W}/objstm.pdf",5,objstm=True)
own=gen(f"{W}/owner.pdf",3,encryption=pymupdf.PDF_ENCRYPT_AES_256,owner_pw="o",user_pw="")
rc4=gen(f"{W}/rc4.pdf",3,encryption=pymupdf.PDF_ENCRYPT_RC4_128,owner_pw="o",user_pw="")
lck=gen(f"{W}/locked.pdf",2,encryption=pymupdf.PDF_ENCRYPT_AES_256,owner_pw="o",user_pw="u")
# inherited attributes: pypdf-built file where MediaBox/Resources live on the Pages node
w=pypdf.PdfWriter(clone_from=g1)
root=w.root_object["/Pages"].get_object(); root[pypdf.generic.NameObject("/MediaBox")]=pypdf.generic.ArrayObject([pypdf.generic.NumberObject(x) for x in (0,0,300,500)])
for k in root["/Kids"]:
    k=k.get_object()
    if k["/MediaBox"][2]==400: del k["/MediaBox"]
w.write(f"{W}/inherit.pdf"); inh=f"{W}/inherit.pdf"

import pypdf as _p
for name,user,alg in [("py_owner.pdf","","AES-256"),("py_locked.pdf","u","AES-256"),("py_rc4.pdf","","RC4-128")]:
    _w=_p.PdfWriter(clone_from=g1); _w.encrypt(user_password=user, owner_password="o", algorithm=alg); _w.write(f"{W}/{name}")
pyown, pyrc4, pylck = f"{W}/py_owner.pdf", f"{W}/py_rc4.pdf", f"{W}/py_locked.pdf"
bad=[f for f in real if "paper-100k" in f]; real=[f for f in real if f not in bad]
for f in bad:
    r=mfl("pdf","info",f); check("damaged file gives clean error", not r["ok"] and "damaged" in r["error"], r)
for f in (own, rc4):
    r=mfl("pdf","info",f); check(f"inline-encrypt flagged {os.path.basename(f)}", not r["ok"] and r["error"].startswith("UNSUPPORTED_ENCRYPTION"), r)
r=mfl("pdf","info",pylck); check("pypdf locked refused", not r["ok"] and "password-protected" in r["error"], r)
inputs=[g1,g2,pyown,pyrc4,inh]+real
for f in inputs:
    n=pymupdf.open(f).page_count
    r=mfl("pdf","info",f); check(f"info {os.path.basename(f)}", r.get("ok") and r["pages"]==n, r)
r=mfl("pdf","info",lck); check("inline locked pdf refused", not r["ok"], r)
for f in (pyown,pyrc4):
    out=f"{W}/dec_{os.path.basename(f)}"; mfl("pdf","delete",f,"--pages","1","-o",out)
    d=pymupdf.open(out); check(f"output of {os.path.basename(f)} opens without password", not d.needs_pass and d.page_count==5)

# --- delete ---
for f in inputs:
    n=pymupdf.open(f).page_count
    if n<3: continue
    out=f"{W}/del_{os.path.basename(f)}"
    r=mfl("pdf","delete",f,"--pages","2-3","-o",out)
    exp=[s for i,s in enumerate(sig(f)) if i not in (1,2)]
    check(f"delete {os.path.basename(f)}", r.get("ok") and sig(out)==exp, r if not r.get("ok") else "content differs")
r=mfl("pdf","delete",g1,"--pages","1-6","-o",f"{W}/x.pdf"); check("delete all refused", not r["ok"] and "all pages" in r["error"])
r=mfl("pdf","delete",g1,"--pages","2, x","-o",f"{W}/x.pdf"); check("bad range message", not r["ok"] and "not a valid page" in r["error"])
toc=pymupdf.open(f"{W}/del_gen.pdf").get_toc(); check("delete keeps bookmarks", len(toc)>=1, toc)

# --- split ---
for f in [g1,g2,inh]+real[:3]:
    n=pymupdf.open(f).page_count; d=f"{W}/split_{os.path.basename(f)}"; os.makedirs(d)
    r=mfl("pdf","split",f,"-d",d); s=sig(f)
    ok=r.get("ok") and len(r["files"])==n and all(sig(p)==[s[i]] for i,p in enumerate(r["files"]))
    check(f"split pages {os.path.basename(f)}", ok, r if not r.get("ok") else "")
    if n>=4:
        r=mfl("pdf","split",f,"-d",d,"--ranges","1-2, 4")
        ok=r.get("ok") and [sig(p) for p in r["files"]]==[s[0:2],[s[3]]] and os.path.basename(r["files"][0]).endswith("_p1-2.pdf")
        check(f"split ranges {os.path.basename(f)}", ok, r)

# --- merge ---
allin=[g1,g2,pyown,inh]+real
out=f"{W}/merged.pdf"; r=mfl("pdf","merge","-o",out,*allin)
exp=sum((sig(f) for f in allin),[])
check("merge all", r.get("ok") and sig(out)==exp, r if not r.get("ok") else f"{len(sig(out))} vs {len(exp)}")
r=mfl("pdf","merge","-o",f"{W}/m2.pdf",g1,g2,"--pages","5-6","--pages","1")
check("merge with ranges", r.get("ok") and sig(f"{W}/m2.pdf")==sig(g1)[4:6]+sig(g2)[0:1], r)
r=mfl("pdf","merge","-o",f"{W}/m3.pdf",g1,pylck); check("merge locked refused", not r["ok"] and "py_locked.pdf" in r["error"])
check("failed merge leaves no file/temp", not os.path.exists(f"{W}/m3.pdf") and not glob.glob(f"{W}/.mfl_*"))
# validity with a strict 3rd reader
for p in [out,f"{W}/m2.pdf",f"{W}/del_gen.pdf"]:
    try: rd=pypdf.PdfReader(p, strict=True); [pg.extract_text() for pg in rd.pages]; ok=True
    except Exception as e: ok=False; print(e)
    check(f"pypdf strict reads {os.path.basename(p)}", ok)

# --- metadata ---
m=f"{W}/meta.pdf"; shutil.copy(g2,m)
r=mfl("pdf","meta","set",m,"--set","title=Héllo wörld ✓","--set","author=")
md=pymupdf.open(m).metadata; check("meta set unicode + remove", r.get("ok") and md["title"]=="Héllo wörld ✓" and md["author"]=="", (r,md))
check("meta keeps pages", sig(m)==sig(g2))
b4=open(pyown,"rb").read(); r=mfl("pdf","meta","set",pyown,"--set","title=x")
check("meta refuses encrypted, file untouched", not r["ok"] and "Encrypted" in r["error"] and open(pyown,"rb").read()==b4, r)
r=mfl("pdf","meta","set",m,"--set","bogus=1"); check("meta unknown key", not r["ok"])
r=mfl("pdf","meta","get",g1); check("meta get", r.get("ok") and r["metadata"]["title"]=="Gen" and r["metadata"]["author"]=="Bob", r)


# ── images + Office ─────────────────────────────────────────────────────────
import numpy as np
from PIL import Image
from features.image_tools_feature import _enhance, _load_image
from features import metadata_feature as mf
W = os.path.join(ROOT, "img"); os.makedirs(W)

# photo-like test image: gradient + noise + edges
rng=np.random.default_rng(1)
y,x=np.mgrid[0:300,0:400]
arr=np.stack([(x*0.6)%256,(y*0.8)%256,((x+y)*0.3)%256],-1)+rng.normal(0,18,(300,400,3))
arr[100:200,150:250]=[250,30,30]
Image.fromarray(arr.clip(0,255).astype("uint8")).save(f"{W}/photo.png")
for name,(b,c,s,co) in {"bright":(1.4,1,1,1),"contrast":(1,1.6,1,1),"sharp":(1,1,2,1),"color":(1,1,1,0.3),"all":(1.2,1.3,1.5,1.4)}.items():
    r=mfl("image","enhance",f"{W}/photo.png","-o",f"{W}/rs_{name}.png","--brightness",b,"--contrast",c,"--sharpness",s,"--color",co)
    py=np.asarray(_enhance(_load_image(f"{W}/photo.png"),b,c,s,co).convert("RGB")).astype(int)
    rs=np.asarray(Image.open(f"{W}/rs_{name}.png").convert("RGB")).astype(int)
    d=np.abs(py-rs); 
    check(f"enhance {name} matches Pillow (max diff {d.max()}, mean {d.mean():.3f})", r.get("ok") and d.max()<=3 and d.mean()<0.6, r)

# EXIF rotation
im=Image.new("RGB",(40,20),"blue"); ex=im.getexif(); ex[0x0112]=6; im.save(f"{W}/rot.jpg",exif=ex)
os.makedirs(f"{W}/out"); r=mfl("image","convert",f"{W}/rot.jpg","-d",f"{W}/out","--format","png")
check("convert applies EXIF rotation", r.get("ok") and Image.open(r["files"][0]).size==(20,40), r)
# transparency -> white in JPEG; kept in PNG/WebP
Image.new("RGBA",(10,10),(0,0,0,0)).save(f"{W}/t.png")
r=mfl("image","convert",f"{W}/t.png","-d",f"{W}/out","--format","jpeg"); check("jpeg flattens on white", Image.open(r["files"][0]).getpixel((0,0))[:3]==(255,255,255))
r=mfl("image","convert",f"{W}/t.png","-d",f"{W}/out","--format","webp"); check("webp keeps alpha", Image.open(r["files"][0]).getpixel((0,0))[3]==0, r)
# quality affects JPEG size
q=[os.path.getsize(mfl("image","convert",f"{W}/photo.png","-d",f"{W}/out","--format","jpeg","--quality",v)["files"][0]) for v in (30,95)]
check(f"jpeg quality works ({q[0]} < {q[1]} bytes)", q[0]<q[1])
# no overwrite
before=open(f"{W}/rot.jpg","rb").read(); r=mfl("image","convert",f"{W}/rot.jpg","-d",W,"--format","jpeg")
check("source never overwritten", open(f"{W}/rot.jpg","rb").read()==before and r["files"][0].endswith("rot (2).jpg"), r)
open(f"{W}/bad.png","wb").write(b"nope"); r=mfl("image","convert",f"{W}/bad.png","-d",W)
check("all-bad batch reports error", not r["ok"] and "bad.png" in r["error"], r)

# Office
from openpyxl import Workbook, load_workbook
wb=Workbook(); wb.properties.title="T & co"; wb.properties.creator="Me"; wb.properties.keywords="k"; wb.active["A1"]="data"; wb.save(f"{W}/b.xlsx")
r=mfl("office","get",f"{W}/b.xlsx"); py=mf._read_ooxml_metadata(f"{W}/b.xlsx")
check("office get matches Python reader", r.get("ok") and all(r["metadata"].get(k)==v for k,v in py.items() if v), (r,py))
zin=zipfile.ZipFile(f"{W}/b.xlsx"); raw_before={i.filename:(i.CRC,i.compress_size) for i in zin.infolist()}; zin.close()
r=mfl("office","set",f"{W}/b.xlsx","--set","title=Nouveau titre é <x>","--set","author=","--set","company=ACME","--set","subject=Sub")
py=mf._read_ooxml_metadata(f"{W}/b.xlsx")
check("office set: change/remove/add", r.get("ok") and py["title"]=="Nouveau titre é <x>" and py["author"] is None and py["company"]=="ACME" and py["subject"]=="Sub", (r,py))
check("xlsx still opens with data", load_workbook(f"{W}/b.xlsx").active["A1"].value=="data")
z=zipfile.ZipFile(f"{W}/b.xlsx"); after={i.filename:(i.CRC,i.compress_size) for i in z.infolist()}
same=[n for n in raw_before if n not in ("docProps/core.xml","docProps/app.xml") and raw_before[n]==after.get(n)]
check("other zip entries copied byte-for-byte", len(same)==len(raw_before)-2 and list(after)==list(raw_before), (raw_before.keys(), after.keys()))
check("zip passes integrity test", z.testzip() is None)
# created date keeps xsi:type
core=z.read("docProps/core.xml").decode(); check("dcterms xsi:type kept", 'xsi:type="dcterms:W3CDTF"' in core, core)
# XXE file
sec=f"{W}/secret.txt"; open(sec,"w").write("TOP-SECRET")
with zipfile.ZipFile(f"{W}/x.docx","w") as zz:
    zz.writestr("docProps/core.xml", f'<?xml version="1.0"?><!DOCTYPE x [<!ENTITY s SYSTEM "file://{sec}">]><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>&s;</dc:title></cp:coreProperties>')
r=mfl("office","get",f"{W}/x.docx"); check("XXE refused", not r["ok"] and "TOP-SECRET" not in json.dumps(r), r)
r=mfl("office","get",f"{W}/bad.png"); check("non-office file clean error", not r["ok"] and "not a valid Office" in r["error"], r)


shutil.rmtree(ROOT, ignore_errors=True)
print("\nFAILED:", fails or "none")
sys.exit(1 if fails else 0)

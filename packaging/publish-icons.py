"""Make the published icon set: every PNG at most 128px (SVGs as they are),
as icons-128.tar, and the index with those icons' sha256s.
usage: publish-icons.py <index.json.xz> <icons.tar> <out-index.json.xz> <out-icons-128.tar>"""
import hashlib, io, json, lzma, subprocess, sys, tarfile
from PIL import Image

index_in, tar_in, index_out, tar_out = sys.argv[1:5]
PNG = b"\x89PNG\r\n\x1a\n"
converted = 0


def to_png(data):
    """Any image ImageMagick reads, as PNG; None if it can't."""
    try:
        out = subprocess.run(["magick", "-", "png:-"], input=data, capture_output=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return out.stdout if out.returncode == 0 and out.stdout[:8] == PNG else None

index = json.load(lzma.open(index_in))
kept = shrunk = 0
with tarfile.open(tar_in) as src, tarfile.open(tar_out, "w") as dst:
    for m in src.getmembers():
        if not m.isfile():
            continue
        attr, _, ext = m.name.rpartition(".")
        pkg = index.get(attr)
        if not pkg or not pkg.get("icon"):
            continue
        data = src.extractfile(m).read()
        if ext == "png" and data[:8] != PNG:
            # Some sources hand out other formats under .png (JPEG XL from
            # Debian's icon sets): made a real PNG, or left out.
            data = to_png(data)
            if data is None:
                continue
            converted += 1
        if ext == "png":
            try:
                img = Image.open(io.BytesIO(data))
            except Exception:
                img = None  # not really a PNG; kept as it is
            if img and max(img.size) > 128:
                img.thumbnail((128, 128), Image.LANCZOS)
                buf = io.BytesIO()
                img.save(buf, "PNG", optimize=True)
                data = buf.getvalue()
                shrunk += 1
        info = tarfile.TarInfo(m.name)
        info.size, info.mtime, info.mode = len(data), 0, 0o644
        dst.addfile(info, io.BytesIO(data))
        pkg["icon"] = hashlib.sha256(data).hexdigest()
        kept += 1
# The tarball only holds icons that are in the index; drop hashes for the rest.
names = {m.rpartition(".")[0] for m in tarfile.open(tar_out).getnames()}
for attr, pkg in index.items():
    if pkg.get("icon") and attr not in names:
        del pkg["icon"]
with lzma.open(index_out, "wt", preset=9) as f:
    json.dump(index, f, separators=(",", ":"), sort_keys=True)
print(f"{kept} icons ({shrunk} scaled down to 128px, {converted} made PNG)")

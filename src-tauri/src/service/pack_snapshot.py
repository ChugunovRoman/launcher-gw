"""Pack worker. Invoked with isolated Python by the launcher, never from a game checkout.

The catalog's versioned author tool bundles the real gw_snapshot builder. Pin its bytes:
neither the game being packed nor an unreviewed "latest" release can supply executable code.
"""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import urllib.request

INDEX = "Global-War-Addons/index"
REPO = "Global-War-Addons/game-snapshots"
TOOL = "tool-cc1a02f4f6e8"
TOOL_SHA = "301d75a7c469d86b910ac0b38ec14891c7b92dc5df7fe3c3694a973d2708bbc0"
NAMES = ("base_snapshot.json.gz", "base_texts.tar.gz")
MARKER = "configs\\gw_release.ltx"


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1024 * 1024):
            sha.update(chunk)
    return sha.hexdigest()


def load_builder(cache):
    tool = cache / (TOOL + ".pyz")
    if not tool.is_file() or digest(tool) != TOOL_SHA:
        url = f"https://github.com/{INDEX}/releases/download/{TOOL}/gw_addon_tool.pyz"
        req = urllib.request.Request(url)
        if _github_token:
            # GitHub redirects the download to a signed CDN URL.
            req.add_unredirected_header("Authorization", "Bearer " + _github_token)
        with urllib.request.urlopen(req, timeout=60) as response:
            data = response.read(4 * 1024 * 1024)
        if hashlib.sha256(data).hexdigest() != TOOL_SHA:
            raise ValueError("Unexpected gw_addon_tool download")
        with tempfile.TemporaryDirectory(dir=cache) as work:
            tmp = Path(work) / "download"
            tmp.write_bytes(data)
            os.replace(tmp, tool)
    sys.path.insert(0, str(tool / "payload/index/tools/addons_snapshot"))
    import builder
    import gametag
    import gw_snapshot
    return builder, gametag, gw_snapshot


def build(root, job, request):
    builder, gametag, gw_snapshot = load_builder(root)
    tag = request["tag"]
    if not gametag.is_tag(tag):
        raise ValueError("Invalid game release tag")
    with tempfile.TemporaryDirectory(dir=root) as work:
        work = Path(work)
        marker = work / "gw_release.ltx"
        marker.write_bytes(request["marker"].encode("utf-8"))
        # The packer supplies the selected files, including its exclusion masks,
        # the patch overlay, and hashes of bytes it actually sent to ZipWriter.
        files, packed = {}, {}
        for rel, path, sha in request["files"]:
            vp = builder.vnorm(rel)
            if vp in files:
                raise ValueError(f"Duplicate game path: {vp}")
            src = marker if vp == MARKER else Path(path)
            st = src.stat()
            files[vp] = (str(src), st.st_size, st.st_mtime_ns)
            if sha:
                packed[vp] = sha
        if not {"configs\\system.ltx", MARKER} <= files.keys():
            raise ValueError("The snapshot requires the complete game data")

        # Adapter for this pinned builder in a one-shot interpreter. Do not copy
        # tens of GB or rescan an unfiltered folder. Hash unchanged patch files here.
        file_list = hashlib.sha256()
        hash_files = builder.hash_files

        def hashes(entries, cache, workers):
            remaining = {k: v for k, v in entries.items() if k not in packed}
            rest, count = hash_files(remaining, cache, workers)
            packed.update(rest)
            for vp in sorted(entries):
                file_list.update(vp.encode("utf-8") + b"\x00" + bytes.fromhex(packed[vp]))
                by_path[entries[vp][0]] = packed[vp]
            return packed, count

        builder.walk = lambda root, patterns: (files, [])
        builder.hash_files = hashes

        # Texts (including #include files) must still match the archive bytes.
        def checked_open(path, mode, **kwargs):
            f = open(path, mode, **kwargs)
            if mode != "rb" or path not in by_path:
                return f
            with f:
                data = f.read()
            if hashlib.sha256(data).hexdigest() != by_path[path]:
                raise ValueError(f"Source changed while packing: {path}")
            return io.BytesIO(data)

        by_path = {}
        builder.open = checked_open
        args = ["build", request["gamedata"], "--tag", tag, "--out", str(work)]
        if gw_snapshot.main(args):
            raise ValueError("gw_snapshot failed")
        for path, size, mtime in files.values():
            st = os.stat(path)
            if (size, mtime) != (st.st_size, st.st_mtime_ns):
                raise ValueError(f"Source changed while building the snapshot: {path}")
        meta = {"tag": tag, "files_sha": file_list.hexdigest(), "hashes": [digest(work / name) for name in NAMES]}
        marker.unlink()
        (work / "snapshot.json").write_text(json.dumps(meta), encoding="utf-8")
        if job.exists():
            # A resume or repack must use the exact same bytes (game.created
            # has a timestamp); a manifest alone is not the whole patch base.
            old = read_meta(job)
            if any(old[k] != meta[k] for k in ("tag", "files_sha")) or old["hashes"][1] != meta["hashes"][1]:
                raise ValueError("The snapshot of this pack has changed")
            return
        os.replace(work, job)


def read_meta(job):
    meta = json.loads((job / "snapshot.json").read_text(encoding="utf-8"))
    if meta["hashes"] != [digest(job / name) for name in NAMES]:
        raise ValueError("Snapshot files have changed since packing")
    return meta


_github_token = ""


def gh(*args, missing=False):
    env = {**os.environ, "GH_PROMPT_DISABLED": "1", "GH_HOST": "github.com"}
    if _github_token:
        env["GH_TOKEN"] = _github_token
    p = subprocess.run(["gh", *args], stdin=subprocess.DEVNULL, capture_output=True,
                       timeout=600, env=env)
    if p.returncode:
        err = p.stderr.decode("utf-8", "replace")
        if _github_token:
            err = err.replace(_github_token, "[redacted]")
        if missing and "HTTP 404" in err:
            return None
        raise RuntimeError(err.strip()[-900:] or f"gh {args[0]} failed")
    return p.stdout


def registered(tag, hashes, gametag):
    raw = gh("api", f"repos/{INDEX}/contents/game_releases.ltx?ref=master")
    text = base64.b64decode(json.loads(raw)["content"]).decode("utf-8-sig")
    for line in text.splitlines():
        key, sep, values = line.split(";", 1)[0].partition("=")
        if sep and gametag.same(key.strip(), tag):
            if key.strip() != tag:
                raise ValueError(f"Game version already registered as {key.strip()}")
            if [s.strip().lower() for s in values.split(",")[1:]] != hashes:
                raise ValueError(f"Conflicting snapshot already registered for {tag}")
            return True
    return False


def publish(job):
    meta = read_meta(job)
    tag, hashes = meta["tag"], meta["hashes"]
    _, gametag, _ = load_builder(job.parent)
    if not gametag.is_tag(tag) or len(tag) > 64 or ".." in tag or tag.endswith("."):
        raise ValueError("Invalid snapshot tag")
    if registered(tag, hashes, gametag):
        return
    # Check that the registration workflow is deployed before creating assets.
    workflow = json.loads(gh("api", f"repos/{INDEX}/actions/workflows/register-snapshot.yml"))
    if workflow["state"] != "active":
        raise RuntimeError("The snapshot registration workflow is disabled")
    rel = gh("api", f"repos/{REPO}/releases/tags/{tag}", missing=True)
    if rel is None:
        gh("release", "create", tag, "--repo", REPO, "--title", tag, "--latest=false",
           "--notes", f"GlobalWar game data for addon validation ({tag}).",
           *(str(job / name) for name in NAMES))
    else:
        info = json.loads(rel)
        if info["draft"]:
            raise ValueError(f"Release {tag} is still a draft")
        assets = {a["name"]: a for a in info["assets"]}
        missing = []
        for name, sha in zip(NAMES, hashes):
            if name not in assets:
                missing.append(str(job / name))
            else:
                remote = assets[name].get("digest")
                if not remote:
                    remote = "sha256:" + hashlib.sha256(
                        gh("release", "download", tag, "--repo", REPO, "--pattern", name, "--output", "-")
                    ).hexdigest()
                if remote != "sha256:" + sha:
                    raise ValueError(f"Refusing to overwrite {tag}/{name}")
        if missing:
            gh("release", "upload", tag, "--repo", REPO, *missing)
    gh("workflow", "run", "register-snapshot.yml", "--repo", INDEX, "--ref", "master",
       "-f", f"tag={tag}", "-f", f"snapshot_sha={hashes[0]}", "-f", f"texts_sha={hashes[1]}")
    for _ in range(36):
        time.sleep(5)
        if registered(tag, hashes, gametag):
            return
    raise RuntimeError(f"Check https://github.com/{INDEX}/actions/workflows/register-snapshot.yml ({tag})")


if __name__ == "__main__":
    try:
        if sys.version_info < (3, 10):
            raise RuntimeError("SNAPSHOT_PYTHON_REQUIRED")
        request = json.load(sys.stdin.buffer)
        _github_token = request.pop("github_token", "").strip()
        root = Path(request["root"])
        if request["action"] == "check":
            load_builder(root)
        elif request["action"] == "build":
            build(root, root / request["id"], request)
        elif request["action"] == "publish":
            publish(root / request["id"])
        else:
            raise ValueError("Unknown Pack operation")
    except Exception as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)

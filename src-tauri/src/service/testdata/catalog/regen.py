"""Regenerates the catalog fixture of the launcher tests (service::addon_catalog, service::addon_install) with the real
index builder of catalog/validator (plans/addons_api_support/11-catalog-distribution.md 4.2-4.4), so the launcher reads
exactly what the builder writes.

    python launcher-new/src-tauri/src/service/testdata/catalog/regen.py

Writes next to this file:
    index/    index.json, stats.json, history/, files/   (the index repo as raw serves it)
    assets/<repo name>/<tag>/<asset>                      (the release assets, as GitHub serves them)

The addons of the local organization:
    my_lib     library, api 0.1.0: v1.0.0, v1.1.0
    my_addon   content, depends my_lib: v1.0.0 (api 0.1.0, my_lib >=1.0), v1.1.0 (api 0.1.0, my_lib >=1.1),
               v2.0.0 (api 0.2.0: another major before 1.0)
    big_pack   content, no api_min (compatibility unknown), two parts (.part1.zip, .part2.zip)
    rival      script, api 0.1.0, conflicts = my_addon
Every manifest has `game = Global-War-Dev` (`games` of index.json; the tests' install is that release).
No delta (gw_merge is not needed): the tests give files/<id>/<ver>.merge.json themselves.
"""

import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
GW = os.path.normpath(os.path.join(HERE, "..", "..", "..", "..", "..", ".."))
VALIDATOR = os.path.join(GW, "catalog", "validator")
sys.path.insert(0, VALIDATOR)
sys.path.insert(0, os.path.join(VALIDATOR, "tests"))

import util  # noqa: E402  (catalog/validator/tests/util.py: card_tree, make_addon)
from gwcat import index_build, package  # noqa: E402
from gwcat.indexcfg import IndexConfig  # noqa: E402
from gwcat.report import Report  # noqa: E402

ORG = "Global-War-Addons"
T0 = "2026-11-05T10:00:00Z"


def quiet(_msg):
    pass


def manifest(addon_id, version, addon_type, api="0.1.0", extra=""):
    api_line = "api_min = %s\n" % api if api else ""
    return ("[addon]\nid = %s\nversion = %s\ntype = %s\ngame = Global-War-Dev\n%s%s\n[lua]\nentry = %s_main\n"
            % (addon_id, version, addon_type, api_line, extra, addon_id))


def card(addon_id, name, summary):
    tree = util.card_tree(**{"addon.ltx": None})
    tree["catalog/catalog.ltx"] = ("[catalog]\nname = %s\nname_ru = %s RU\nsummary = %s\ntags = weapons\n"
                                   "authors = Tester\nmaintainers = tester\n" % (name, name, summary)).encode("utf-8")
    tree["addon.ltx"] = manifest(addon_id, "1.0.0", "content").encode("utf-8")
    return tree


class Org:
    def __init__(self, root):
        self.root = root
        self.repos = []
        self.next_id = 1
        os.makedirs(root, exist_ok=True)

    def save(self):
        with open(os.path.join(self.root, "repos.json"), "w", encoding="utf-8") as f:
            json.dump(self.repos, f)

    def add_repo(self, name, tree, stars):
        self.repos.append({"name": name, "stars": stars})
        self.save()
        for rel, data in tree.items():
            p = os.path.join(self.root, name, "head", *rel.split("/"))
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as f:
                f.write(data)

    def release(self, name, tag, folder, pre=False, date="2026-11-01T00:00:00Z", part_max=None, downloads=3):
        files = package.folder_files(folder, Report("f"))
        kw = {"part_max": part_max} if part_max else {}
        zips = package.make_zips(folder, files, os.path.join(self.root, name, "assets", tag), name, tag[1:], **kw)
        p = os.path.join(self.root, name, "releases.json")
        rels = []
        if os.path.isfile(p):
            with open(p, encoding="utf-8") as f:
                rels = json.load(f)
        assets = []
        for z in zips:
            assets.append({"id": self.next_id, "name": os.path.basename(z), "updated_at": date,
                           "download_count": downloads})
            self.next_id += 1
        rels.append({"id": self.next_id, "tag": tag, "body": "Changes of %s" % tag, "draft": False,
                     "prerelease": pre, "published_at": date, "assets": assets})
        self.next_id += 1
        with open(p, "w", encoding="utf-8") as f:
            json.dump(rels, f, indent=1)


def addon_folder(tmp, addon_id, version, addon_type, api="0.1.0", extra="", payload=None):
    rel = "src/%s/%s" % (addon_id, version)
    tmp.write(rel + "/addon.ltx", manifest(addon_id, version, addon_type, api, extra))
    tmp.write(rel + "/gamedata/scripts/%s_main.script" % addon_id,
              "-- %s %s\nfunction on_load(ctx)\nend\n" % (addon_id, version))
    for k, v in (payload or {}).items():
        tmp.write(rel + "/" + k, v)
    return os.path.join(tmp.path, *rel.split("/"))


def main():
    tmp = util.TempDir()
    try:
        index = os.path.join(tmp.path, "index")
        shutil.copytree(util.INDEX_SKELETON, index, ignore=shutil.ignore_patterns(
            ".github", "ci", "tools", "files", "history", "state", "index.json", "stats.json", ".git"))
        org = Org(os.path.join(tmp.path, "org"))
        org.add_repo("my_lib", card("my_lib", "My lib", "A library"), stars=2)
        org.add_repo("my_addon", card("my_addon", "My addon", "Uses my_lib"), stars=5)
        org.add_repo("big_pack", card("big_pack", "Big pack", "Two parts"), stars=1)
        org.add_repo("rival", card("rival", "Rival", "Conflicts with my_addon"), stars=0)

        org.release("my_lib", "v1.0.0", addon_folder(tmp, "my_lib", "1.0.0", "library"), date="2026-10-01T00:00:00Z")
        org.release("my_lib", "v1.1.0", addon_folder(tmp, "my_lib", "1.1.0", "library"), date="2026-10-02T00:00:00Z")
        org.release("my_addon", "v1.0.0", addon_folder(tmp, "my_addon", "1.0.0", "content",
                                                       extra="depends = my_lib >=1.0\n"), date="2026-10-03T00:00:00Z")
        org.release("my_addon", "v1.1.0", addon_folder(tmp, "my_addon", "1.1.0", "content",
                                                       extra="depends = my_lib >=1.1\n"), date="2026-10-04T00:00:00Z")
        org.release("my_addon", "v2.0.0", addon_folder(tmp, "my_addon", "2.0.0", "content", api="0.2.0",
                                                       extra="depends = my_lib\n"), date="2026-10-05T00:00:00Z")
        big = {"gamedata/textures/big_%d.dds" % i: bytes([i]) * 3000 for i in range(4)}
        org.release("big_pack", "v1.0.0", addon_folder(tmp, "big_pack", "1.0.0", "content", api="", payload=big),
                    date="2026-10-06T00:00:00Z", part_max=7000)
        org.release("rival", "v1.0.0", addon_folder(tmp, "rival", "1.0.0", "script",
                                                    extra="conflicts = my_addon\n"), date="2026-10-07T00:00:00Z")

        provider = __import__("gwcat.providers", fromlist=["LocalProvider"]).LocalProvider(org.root, ORG)
        idx = index_build.Index(index)
        index_build.ingest(idx, provider, IndexConfig(index), None, quiet, now=T0)
        # The first publication of an addon waits for a moderator: approve every pending version
        for name in ("state",):
            for fn in sorted(os.listdir(os.path.join(index, name))):
                with open(os.path.join(index, name, fn), encoding="utf-8") as f:
                    st = json.load(f)
                for ver, sv in sorted(st["versions"].items()):
                    if sv["status"] == "pending":
                        index_build.review(idx, st["id"], ver, "approve", now=T0)
        index_build.ingest(idx, provider, IndexConfig(index), None, quiet, now=T0)
        index_build.render(idx, IndexConfig(index), quiet, now=T0)
        index_build.stats(idx, provider, quiet, now=T0)

        with open(os.path.join(HERE, "icon.webp"), "wb") as icon:
            icon.write(util.WEBP_256)
        out_index = os.path.join(HERE, "index")
        out_assets = os.path.join(HERE, "assets")
        for d in (out_index, out_assets):
            shutil.rmtree(d, ignore_errors=True)
        os.makedirs(out_index)
        for name in ("index.json", "stats.json"):
            shutil.copyfile(os.path.join(index, name), os.path.join(out_index, name))
        for name in ("history", "files"):
            shutil.copytree(os.path.join(index, name), os.path.join(out_index, name))
        for repo in ("my_lib", "my_addon", "big_pack", "rival"):
            shutil.copytree(os.path.join(org.root, repo, "assets"), os.path.join(out_assets, repo))
        with open(os.path.join(out_index, "index.json"), encoding="utf-8") as f:
            data = json.load(f)
        print("addons:", ", ".join("%s %s" % (a["id"], [v["v"] for v in a["latest"]]) for a in data["addons"]))
    finally:
        tmp.cleanup()


if __name__ == "__main__":
    tempfile.tempdir = None
    main()

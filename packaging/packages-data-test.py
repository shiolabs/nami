"""Tests for packages-data.py's community packages: python3 -I packaging/packages-data-test.py"""
import json
import lzma
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "packages-data.py")

CATALOG = {
    "ripgrep": {"name": "ripgrep-15.1.0", "mainProgram": "rg", "description": "Searches files", "license": "MIT", "popularity": 9},
    "fzf": {"name": "fzf-0.70.0", "mainProgram": "fzf", "description": "A fuzzy finder", "license": "MIT", "popularity": 5},
    # nami's own package (packaging/extra-apps.py): it has a publisher.
    "notebook": {"name": "notebook-2.1.0", "description": "Notes", "publisher": "Ada Lovelace", "popularity": 1},
}
# The app pages' {attr: [title, icon, page]} (packaging/apps-data.py).
APPS = {"fzf": ["fzf", "fzf.png", "fzf"]}


def recipe(name, repo, stars=0, **more):
    r = {
        "name": name, "description": f"{name}, from {repo}", "version": "1.0",
        "address": f"github:{repo}/packages/{name}", "repo": repo, "path": f"packages/{name}",
        "commit": "a" * 40, "committed": "2026-12-01", "stars": stars, "license": "MIT",
        "builds": True, "services": [], "sets_up": [], "downloads": [],
        "forked_from": None, "forks": 0, "status": "listed", "reason": None, "tested": ["parses", "builds"],
    }
    r.update(more)
    return r


COMMUNITY = {"format": 1, "made": "2026-12-07T05:41:00Z", "recipes": [
    recipe("fzf", "ada/nami-packages", stars=12, version="0.75.0", forks=1, services=["fzfd.service"],
           icon="fzf", kinds=["shell", "newer"], catalog_version="0.70.0", systems=["x86_64-linux", "aarch64-darwin"],
           files={"package.nami.yaml": "# fzf\nservices:\n  - fzfd.service\n", "checks.nami.yaml": "fzf:\n  run: fzf --version\n"},
           files_left_out=["big.patch (80 KB, over 64 KB)"],
           effects=[{"kind": "unit", "scope": "system", "name": "fzfd.service", "enabled": True, "starts": "boot", "runs_as": None}],
           effect_tags=["service"]),
    # A copy of a listed package: under it (the search shows the original).
    recipe("fzf", "ada/more-packages", forked_from="github:ada/nami-packages/packages/fzf"),
    # A copy of one that isn't listed: shown, with where it's from.
    recipe("tidy", "ada/more-packages", stars=3, forked_from="github:ada/gone/packages/tidy"),
    recipe("broken", "ada/nami-packages", stars=40, status="failed", reason="doesn't build: no source"),
    recipe("notes", "ada/nami-packages", stars=3, license=None, version=""),
]}


class PackagesData(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.site = os.path.join(self.dir, "site")
        os.makedirs(os.path.join(self.site, "menu", "rev1"))
        with open(os.path.join(self.site, "menu", "nixos-unstable"), "w") as f:
            f.write("rev1\n")
        with open(os.path.join(self.site, "menu", "rev1", "index-x86_64-linux.json.xz"), "wb") as f:
            f.write(lzma.compress(json.dumps(CATALOG).encode()))
        self.apps = os.path.join(self.dir, "apps.json")
        with open(self.apps, "w") as f:
            json.dump(APPS, f)

    def tearDown(self):
        shutil.rmtree(self.dir)

    def run_it(self, out, community=None):
        path = os.path.join(self.site, "menu", "community.json")
        if community is None:
            if os.path.exists(path):
                os.remove(path)
        else:
            with open(path, "w") as f:
                f.write(community if isinstance(community, str) else json.dumps(community))
        out = os.path.join(self.dir, out)
        subprocess.run([sys.executable, "-I", SCRIPT, self.site, out, self.apps], check=True, capture_output=True)
        with open(os.path.join(out, "live")) as f:
            live = json.load(f)
        files = {}
        for name in sorted(os.listdir(os.path.join(out, live["v"]))):
            with open(os.path.join(out, live["v"], name), "rb") as f:
                files[name] = f.read()
        return live, files

    def test_without_an_index_nothing_changes(self):
        live, files = self.run_it("none")
        self.assertEqual(live, {"v": "rev1", "platforms": "x86_64-linux", "count": 3})
        self.assertEqual(sorted(files), ["about.json", "apps.json", "names.json", "platforms.json"])

    def test_a_broken_index_is_no_community(self):
        live, files = self.run_it("broken", "{not json")
        self.assertNotIn("community", live)
        self.assertEqual(sorted(files), ["about.json", "apps.json", "names.json", "platforms.json"])

    def test_no_listed_package_is_no_community(self):
        live, _ = self.run_it("failed", {"format": 1, "recipes": [COMMUNITY["recipes"][3]]})
        self.assertNotIn("community", live)

    def test_community_packages(self):
        _, before = self.run_it("none")
        live, files = self.run_it("with", COMMUNITY)
        name = live["community"]
        self.assertRegex(name, r"^community-[0-9a-f]{12}\.json$")
        # The catalog's files are as they were.
        shown = json.loads(files[name])
        # Each package's own files in a file of their own, named in its entry.
        text = shown[0].pop("text")
        self.assertRegex(text, r"^package-[0-9a-f]{12}\.json$")
        self.assertEqual(json.loads(files[text]), {
            "files": {"package.nami.yaml": "# fzf\nservices:\n  - fzfd.service\n", "checks.nami.yaml": "fzf:\n  run: fzf --version\n"},
            "files_left_out": ["big.patch (80 KB, over 64 KB)"]})
        self.assertTrue(all("text" not in r for r in shown[1:]))
        # The catalog's files are as they were.
        self.assertEqual({k: v for k, v in files.items() if k not in (name, text)}, before)
        self.assertEqual([(r["repo"], r["name"]) for r in shown],
                         [("ada/nami-packages", "fzf"), ("ada/nami-packages", "notes"), ("ada/more-packages", "tidy"), ("ada/more-packages", "fzf")])
        fzf, notes, tidy, copy = shown
        self.assertEqual(fzf, {
            "name": "fzf", "version": "0.75.0", "description": "fzf, from ada/nami-packages",
            "address": "github:ada/nami-packages/packages/fzf", "repo": "ada/nami-packages", "path": "packages/fzf",
            "commit": "a" * 40, "committed": "2026-12-01", "stars": 12, "license": "MIT", "builds": True,
            "tested": ["parses", "builds"], "icon": "fzf.png", "catalog_version": "0.70.0",
            "kinds": ["shell", "newer"], "systems": ["x86_64-linux", "aarch64-darwin"], "services": ["fzfd.service"], "forks": 1,
            "effects": [{"kind": "unit", "scope": "system", "name": "fzfd.service", "enabled": True, "starts": "boot", "runs_as": None}],
            "effect_tags": ["service"]})
        self.assertEqual(copy["under"], "github:ada/nami-packages/packages/fzf")
        self.assertEqual(tidy["forked_from"], "github:ada/gone/packages/tidy")
        self.assertNotIn("under", tidy)
        self.assertNotIn("forks", tidy)
        self.assertNotIn("icon", notes)
        self.assertIsNone(notes["license"])
        self.assertEqual(notes["version"], "")
        self.assertNotIn("services", notes)

    def test_nami_packages_are_marked(self):
        live, files = self.run_it("marked")
        names = {l.split("\t")[0]: l.split("\t")[3] for l in json.loads(files["names.json"]).split("\n")}
        self.assertEqual(names["notebook"], "n")
        self.assertEqual(names["ripgrep"], "")
        self.assertEqual(names["fzf"], "a")

    def test_a_new_index_is_a_new_file(self):
        first, _ = self.run_it("one", COMMUNITY)
        again, _ = self.run_it("again", COMMUNITY)
        changed = json.loads(json.dumps(COMMUNITY))
        changed["recipes"][0]["stars"] = 13
        other, _ = self.run_it("two", changed)
        self.assertEqual(first, again)
        self.assertEqual(first["v"], other["v"])
        self.assertNotEqual(first["community"], other["community"])


if __name__ == "__main__":
    unittest.main()

"""Tests for packages-data.py's community packages, Homebrew's casks, Flathub's apps and the AUR's names:
python3 -I packaging/packages-data-test.py (no network: Homebrew, Flathub and the AUR are fixtures)"""
import gzip
import hashlib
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
           icon="fzf", kinds=["shell", "newer"], catalog_version="0.70.0", tested_on="2026-12-06", systems=["x86_64-linux", "aarch64-darwin"],
           files={"package.nami": "// fzf\npackage fzf {\n\tservices {\n\t\tfzfd.service\n\t}\n}\n", "checks.nami": "test `fzf --version` \"0\"\n"},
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

    def run_it(self, out, community=None, env=None):
        path = os.path.join(self.site, "menu", "community.json")
        if community is None:
            if os.path.exists(path):
                os.remove(path)
        else:
            with open(path, "w") as f:
                f.write(community if isinstance(community, str) else json.dumps(community))
        out = os.path.join(self.dir, out)
        # Homebrew, Flathub and the AUR only from fixtures (nowhere, unless a test gives some).
        nowhere = os.path.join(self.dir, "nowhere")
        own = {k: v for k, v in os.environ.items() if k not in ("FLATHUB_ICONS", "FLATHUB_MEDIA")}
        env = {**own, "HOMEBREW_CASKS": nowhere, "HOMEBREW_INSTALLS": nowhere, "FLATHUB_API": nowhere, "FLATHUB_APPSTREAM": nowhere, "AUR_META": nowhere,
               "ICON_CACHE": os.path.join(self.dir, "icon-cache"), **(env or {})}
        subprocess.run([sys.executable, "-I", SCRIPT, self.site, out, self.apps], check=True, capture_output=True, env=env)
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
            "files": {"package.nami": "// fzf\npackage fzf {\n\tservices {\n\t\tfzfd.service\n\t}\n}\n", "checks.nami": "test `fzf --version` \"0\"\n"},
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
            "tested": ["parses", "builds"], "icon": "fzf.png", "tested_on": "2026-12-06", "catalog_version": "0.70.0",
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

    def test_a_plugin_and_its_picture(self):
        style = {"name": "Ri<b>so</b>", "corners": 0, "light": {"text": "#1d2f8f"}, "odd": ["x"]}
        live, files = self.run_it("style", {"format": 1, "recipes": [recipe("riso", "ada/nami-packages", kinds=["design"], design=style)]})
        self.assertEqual(json.loads(files[live["community"]])[0]["design"], {"name": "Ri so", "corners": 0, "light": {"text": "#1d2f8f"}})
        with_one = {"format": 1, "recipes": [recipe("rates", "ada/nami-packages", kinds=["plugin"], plugin={
            "id": "rates", "folder": "plugin", "name": "Rates", "about": "One <b>rate</b>.", "places": ["bar"], "hosts": ["api.example.com"], "commands": [], "files": False, "runs": []})]}
        want = {"id": "rates", "name": "Rates", "about": "One rate .", "places": ["bar"], "hosts": ["api.example.com"]}
        live, files = self.run_it("plugin", with_one)
        self.assertEqual(json.loads(files[live["community"]])[0]["plugin"], want)
        # The picture's name is the one packaging/plugin-pictures.py gives it.
        repos, repo = os.path.join(self.dir, "repos.json"), os.path.join(self.dir, "repo")
        os.makedirs(os.path.join(repo, "packages", "rates", "plugin"))
        with open(repos, "w") as f:
            json.dump([{"repo": "ada/nami-packages", "commit": "a" * 40, "dir": repo}], f)
        draw = os.path.join(self.dir, "draw")
        with open(draw, "w") as f:
            f.write('#!/bin/sh\n[ -d "$1" ] && for l in light dark; do printf "\\211PNG\\r\\n\\032\\n\\0\\0\\0\\015IHDR\\0\\0\\001\\270\\0\\0\\001\\360" > "${4%.png}-$l.png"; done\n')
        os.chmod(draw, 0o755)
        pictures = [sys.executable, "-I", os.path.join(os.path.dirname(SCRIPT), "plugin-pictures.py"), "--list", os.path.join(self.site, "menu", "community.json"),
                    "--repos", repos, "--base", self.site, "--out", os.path.join(self.site, "menu", "plugins"), "--", draw]
        self.assertIn("1 plugins drawn", subprocess.run(pictures, check=True, capture_output=True, text=True).stdout)
        live, files = self.run_it("pictured", with_one)
        got = json.loads(files[live["community"]])[0]["plugin"]
        self.assertTrue(os.path.exists(os.path.join(self.site, "menu", "plugins", got.pop("picture") + "-dark.png")))
        self.assertEqual(got, {**want, "size": [440, 496]})
        # Drawn before: not again. One outside its repo: never.
        self.assertIn("0 plugins drawn", subprocess.run(pictures, check=True, capture_output=True, text=True).stdout)
        shutil.rmtree(os.path.join(self.site, "menu", "plugins"))
        shutil.rmtree(os.path.join(repo, "packages", "rates", "plugin"))
        os.symlink("/usr", os.path.join(repo, "packages", "rates", "plugin"))
        self.assertIn("0 plugins drawn", subprocess.run(pictures, check=True, capture_output=True, text=True).stdout)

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


    def fixture(self, name, data):
        path = os.path.join(self.dir, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(data if isinstance(data, str) else json.dumps(data))
        return path

    def mac_catalog(self, icons):
        """A Mac's catalog beside Linux's, with the casks' icons it names."""
        with open(os.path.join(self.site, "menu", "rev1", "index-aarch64-darwin.json.xz"), "wb") as f:
            f.write(lzma.compress(json.dumps({**CATALOG, "nami:cask-icons": {"name": "nami-cask-icons-1", "outputs": {}, "uncached": True, **icons}}).encode()))

    def casks(self):
        return self.fixture("cask.json", [
            {"token": "firefox", "name": ["Mozilla Firefox"], "desc": "Web browser", "homepage": "https://www.mozilla.org/firefox/", "version": "150.0", "deprecated": False, "disabled": False},
            {"token": "rectangle", "name": ["Rectangle"], "desc": "Move and resize <b>windows</b> &amp; more", "homepage": "javascript:alert(1)", "version": "0.80"},
            {"token": "old-app", "name": ["Old"], "desc": "Gone", "homepage": "https://old.example", "version": "1", "deprecated": True},
            {"token": "dead-app", "name": ["Dead"], "desc": "Disabled", "version": "1", "disabled": True},
            {"token": "../evil", "name": ["Evil"]},
            {"token": "Upper", "name": ["Upper"]},
            {"token": "weird", "name": "<img src=x onerror=alert(1)>", "desc": ["not text"], "homepage": 7, "version": {"v": 1}},
            {"token": "long", "name": ["x" * 500], "desc": "line\none\u0000\u202etwo", "homepage": "https://example.org/" + "a" * 600},
            "not a cask",
        ])

    def test_homebrew_casks(self):
        self.mac_catalog({"cask_icons": {"firefox": "a" * 64, "../x": "b" * 64}, "cask_icons_later": {"rectangle": "c" * 64, "long": "not a sha"}})
        installs = self.fixture("installs.json", {"items": [{"cask": "rectangle", "count": "2,000"}, {"cask": "firefox", "count": "1,000"}, {"cask": 7}]})
        live, files = self.run_it("casks", env={"HOMEBREW_CASKS": self.casks(), "HOMEBREW_INSTALLS": installs})
        name = live["homebrew"]
        self.assertRegex(name, r"^homebrew-[0-9a-f]{12}\.json$")
        self.assertNotIn("flathub", live)
        rows = json.loads(files[name])
        self.assertEqual([r[0] for r in rows], ["rectangle", "firefox", "long", "old-app", "weird"])
        by = {r[0]: r for r in rows}
        self.assertEqual(by["firefox"], ["firefox", "Mozilla Firefox", "Web browser", "150.0", "https://www.mozilla.org/firefox/", "a" * 64, 0])
        # Markup stripped (the page escapes the rest), a homepage only http(s).
        self.assertEqual(by["rectangle"], ["rectangle", "Rectangle", "Move and resize windows & more", "0.80", "", "c" * 64, 0])
        self.assertEqual(by["old-app"][6], 1)
        self.assertEqual(by["weird"], ["weird", "weird", "", "", "", "", 0])
        self.assertEqual(len(by["long"][1]), 100)
        self.assertEqual(by["long"][2], "line one two")
        self.assertEqual(by["long"][4], "")
        self.assertEqual(by["long"][5], "")

    def test_flathub_apps(self):
        api = os.path.join(self.dir, "flathub")
        self.fixture("flathub/search-1.json", {"totalPages": 2, "hits": [
            {"app_id": "org.gnome.Calculator", "name": "Calculator", "summary": "Perform <i>arithmetic</i>", "type": "desktop-application", "installs_last_month": 50},
            {"app_id": "org.freedesktop.Platform", "name": "Platform", "type": "runtime"},
            {"app_id": "com.example.Old", "name": "Old", "type": "desktop-application", "isEol": True},
            {"app_id": "bad id", "name": "Bad"},
            {"app_id": "com.example.Evil", "name": "Evil", "summary": 7, "homepage": "javascript:alert(1)", "installs_last_month": "9"},
        ]})
        self.fixture("flathub/search-2.json", {"totalPages": 2, "hits": [
            {"app_id": "org.mozilla.firefox", "name": "Firefox", "summary": "Web browser", "installs_last_month": 500, "urls": {"homepage": "https://www.mozilla.org"}},
        ]})
        # One the search left out, from Flathub's list of apps and its own page.
        self.fixture("flathub/appstream.json", ["org.gnome.Calculator", "org.kde.kate", "../../etc", "org.gone.App"])
        self.fixture("flathub/appstream/org.kde.kate.json", {"id": "org.kde.kate", "name": "Kate", "summary": "Advanced text editor", "type": "desktop-application", "urls": {"homepage": "https://kate-editor.org"}})
        live, files = self.run_it("flathub", env={"FLATHUB_API": api})
        rows = json.loads(files[live["flathub"]])
        self.assertNotIn("homebrew", live)
        self.assertEqual(live["counts"], {"flathub": 4})
        # Without Flathub's appstream and FLATHUB_ICONS: no versions, no icons.
        self.assertEqual(rows, [
            ["org.mozilla.firefox", "Firefox", "Web browser", "https://www.mozilla.org", "", ""],
            ["org.gnome.Calculator", "Calculator", "Perform arithmetic", "", "", ""],
            ["com.example.Evil", "Evil", "", "", "", ""],
            ["org.kde.kate", "Kate", "Advanced text editor", "https://kate-editor.org", "", ""],
        ])

    def test_flathub_versions_and_icons(self):
        api = os.path.join(self.dir, "flathub")
        media = "https://dl.flathub.org/media/"
        self.fixture("flathub/search-1.json", {"totalPages": 1, "hits": [
            {"app_id": "md.obsidian.Obsidian", "name": "Obsidian", "summary": "Notes", "installs_last_month": 9,
             "icon": media + "md/obsidian/Obsidian/abc/icons/128x128/md.obsidian.Obsidian.png"},
            # Its icon from the appstream (the API named none).
            {"app_id": "org.gnome.Calculator", "name": "Calculator", "summary": "Sums", "installs_last_month": 8},
            # An icon from anywhere else, one that isn't a PNG, one too big, one out of the media, one missing: none.
            {"app_id": "com.example.Elsewhere", "name": "Elsewhere", "installs_last_month": 7, "icon": "https://evil.example/x.png"},
            {"app_id": "com.example.Fake", "name": "Fake", "installs_last_month": 6, "icon": media + "fake/icon.png"},
            {"app_id": "com.example.Huge", "name": "Huge", "installs_last_month": 5, "icon": media + "huge/icon.png"},
            {"app_id": "com.example.Up", "name": "Up", "installs_last_month": 4, "icon": media + "../../etc/passwd.png"},
            {"app_id": "com.example.Gone", "name": "Gone", "installs_last_month": 3, "icon": media + "gone/icon.png"},
        ]})
        self.fixture("flathub/appstream.json", [])
        xml = """<?xml version="1.0"?><components>
          <component type="desktop-application"><id>md.obsidian.Obsidian</id>
            <url type="bugtracker">https://example.org/bugs</url><url type="homepage">https://obsidian.md/</url>
            <releases><release timestamp="100" version="1.14.0"/><release timestamp="300" version="1.16.0-beta" type="development"/>
              <release timestamp="200" version="1.15.1"/></releases></component>
          <component type="desktop-application"><id>org.gnome.Calculator.desktop</id>
            <icon type="remote" width="64" height="64">https://dl.flathub.org/media/org/gnome/Calculator/x/icons/64x64/c.png</icon>
            <icon type="remote" width="128" height="128">https://dl.flathub.org/media/org/gnome/Calculator/x/icons/128x128/c.png</icon>
            <releases><release timestamp="5" version="&lt;b&gt;49.1&lt;/b&gt;"/></releases></component>
        </components>"""
        path = os.path.join(self.dir, "appstream.xml.gz")
        with open(path, "wb") as f:
            f.write(gzip.compress(xml.encode()))

        def png(side):
            return b"\x89PNG\r\n\x1a\n" + b"\x00\x00\x00\rIHDR" + side.to_bytes(4, "big") * 2 + b"\x08\x06\x00\x00\x00" + b"\x00" * 4
        local = os.path.join(self.dir, "media")
        icons = {"md/obsidian/Obsidian/abc/icons/128x128/md.obsidian.Obsidian.png": png(128),
                 "org/gnome/Calculator/x/icons/128x128/c.png": png(64),
                 "fake/icon.png": b"<svg/>", "huge/icon.png": png(1024)}
        for name, data in icons.items():
            os.makedirs(os.path.dirname(os.path.join(local, name)), exist_ok=True)
            with open(os.path.join(local, name), "wb") as f:
                f.write(data)
        objects = os.path.join(self.dir, "objects")
        env = {"FLATHUB_API": api, "FLATHUB_APPSTREAM": path, "FLATHUB_ICONS": objects, "FLATHUB_MEDIA": local + "/"}
        live, files = self.run_it("icons", env=env)
        rows = {r[0]: r for r in json.loads(files[live["flathub"]])}
        obsidian, calc = (hashlib.sha256(icons[k]).hexdigest() for k in list(icons)[:2])
        self.assertEqual(rows["md.obsidian.Obsidian"][3:], ["https://obsidian.md/", "1.15.1", obsidian])
        self.assertEqual(rows["org.gnome.Calculator"][3], "")
        self.assertEqual(rows["org.gnome.Calculator"][4:], ["49.1", calc])
        for i in ("com.example.Elsewhere", "com.example.Fake", "com.example.Huge", "com.example.Up", "com.example.Gone"):
            self.assertEqual(rows[i][4:], ["", ""], i)
        self.assertEqual(sorted(os.listdir(objects)), sorted([obsidian, calc]))
        with open(os.path.join(objects, obsidian), "rb") as f:
            self.assertEqual(f.read(), icons["md/obsidian/Obsidian/abc/icons/128x128/md.obsidian.Obsidian.png"])
        # Kept by address: a second run fetches none from Flathub again.
        shutil.rmtree(local)
        shutil.rmtree(objects)
        again, _ = self.run_it("again", env=env)
        self.assertEqual(again["flathub"], live["flathub"])
        self.assertEqual(sorted(os.listdir(objects)), sorted([obsidian, calc]))

    def test_one_that_cant_be_fetched_keeps_the_live_ones(self):
        live, files = self.run_it("first", env={"HOMEBREW_CASKS": self.casks()})
        # The site now serves that search; then Homebrew can't be reached.
        os.makedirs(os.path.join(self.site, "search", live["v"]))
        for name, data in files.items():
            with open(os.path.join(self.site, "search", live["v"], name), "wb") as f:
                f.write(data)
        with open(os.path.join(self.site, "search", "live"), "w") as f:
            json.dump(live, f)
        again, more = self.run_it("second")
        self.assertEqual(again["homebrew"], live["homebrew"])
        self.assertEqual(more[again["homebrew"]], files[live["homebrew"]])
        # A broken list is the same as none.
        self.fixture("broken.json", "{not json")
        third, _ = self.run_it("third", env={"HOMEBREW_CASKS": os.path.join(self.dir, "broken.json")})
        self.assertEqual(third["homebrew"], live["homebrew"])

    def aur_meta(self, name, packages):
        path = os.path.join(self.dir, name)
        with open(path, "wb") as f:
            f.write(gzip.compress(json.dumps(packages).encode()))
        return path

    def test_aur_names(self):
        meta = self.aur_meta("aur.json.gz", [
            {"Name": "visual-studio-code-bin", "NumVotes": 1500, "Popularity": 20.1, "OutOfDate": None, "Description": "not kept"},
            {"Name": "google-chrome", "NumVotes": 2300, "OutOfDate": 1765000000},
            {"Name": "old-thing", "NumVotes": 0, "OutOfDate": 1700000000},
            {"Name": "zzz", "NumVotes": 0},
            {"Name": "Bad Name", "NumVotes": 3}, {"Name": "../evil"}, {"Name": 7}, "not a package",
            {"Name": "odd", "NumVotes": "<b>9</b>"}, {"Name": "flag", "NumVotes": True},
        ])
        live, files = self.run_it("aur", env={"AUR_META": meta})
        self.assertRegex(live["aur"], r"^aur-[0-9a-f]{12}\.json$")
        self.assertEqual(live["counts"], {"aur": 6})
        text = json.loads(files[live["aur"]])
        self.assertEqual(text.split("\n"), ["flag", "google-chrome\t2300\to", "odd", "old-thing\t\to", "visual-studio-code-bin\t1500", "zzz"])
        # Named by what's in it; not gzipped is the same.
        plain = os.path.join(self.dir, "aur.json")
        with open(plain, "wb") as f, open(meta, "rb") as g:
            f.write(gzip.decompress(g.read()))
        again, _ = self.run_it("aur-plain", env={"AUR_META": plain})
        self.assertEqual(again["aur"], live["aur"])
        # The AUR can't be reached: the live search's is kept; with none live, there's none.
        os.makedirs(os.path.join(self.site, "search", live["v"]))
        for name, data in files.items():
            with open(os.path.join(self.site, "search", live["v"], name), "wb") as f:
                f.write(data)
        with open(os.path.join(self.site, "search", "live"), "w") as f:
            json.dump(live, f)
        kept, more = self.run_it("aur-kept")
        self.assertEqual((kept["aur"], kept["counts"]["aur"]), (live["aur"], 6))
        self.assertEqual(more[kept["aur"]], files[live["aur"]])
        os.remove(os.path.join(self.site, "search", "live"))
        none, _ = self.run_it("aur-none", env={"AUR_META": self.fixture("broken.json", "[1, 2")})
        self.assertNotIn("aur", none)
        self.assertNotIn("counts", none)

    def test_the_same_program_from_each_source(self):
        catalog = {
            "spotify": {"name": "spotify-1.2.95", "mainProgram": "spotify", "homepage": "https://www.spotify.com/", "popularity": 9},
            "spotify-player": {"name": "spotify-player-0.21.0", "homepage": "https://github.com/aome510/spotify-player", "popularity": 3},
            "code": {"name": "code-0.6.196", "homepage": "https://github.com/just-every/code", "popularity": 1},
        }
        with open(os.path.join(self.site, "menu", "rev1", "index-x86_64-linux.json.xz"), "wb") as f:
            f.write(lzma.compress(json.dumps(catalog).encode()))
        with open(self.apps, "w") as f:
            json.dump({"spotify": ["Spotify", "spotify.png", "spotify"]}, f)
        casks = self.fixture("spotify-casks.json", [
            {"token": "spotify", "name": ["Spotify"], "desc": "Music streaming service", "homepage": "https://www.spotify.com/", "version": "1.3"},
            {"token": "spotify-soloist", "name": ["Spotify Soloist"], "desc": "Headless Spotify client", "homepage": "https://developer.spotify.com/documentation/soloist", "version": "latest"},
        ])
        api = os.path.join(self.dir, "flathub")
        self.fixture("flathub/search-1.json", {"totalPages": 1, "hits": [
            {"app_id": "com.spotify.Client", "name": "Spotify", "summary": "Online music streaming service", "urls": {"homepage": "https://www.spotify.com"}},
        ]})
        self.fixture("flathub/appstream.json", [])
        meta = self.aur_meta("aur.json.gz", [
            {"Name": "spotify", "NumVotes": 275, "URL": "https://www.spotify.com"},
            {"Name": "spotify-player-git", "URL": "https://github.com/aome510/spotify-player"},
            {"Name": "spotify-adblock", "URL": "https://github.com/abba23/spotify-adblock"},
            {"Name": "code", "URL": "https://github.com/microsoft/vscode"},
        ])
        env = {"HOMEBREW_CASKS": casks, "FLATHUB_API": api, "AUR_META": meta}
        live, files = self.run_it("same", env=env)
        self.assertRegex(live["same"], r"^same-[0-9a-f]{12}\.json$")
        # Spotify from all four; spotify-soloist, spotify-adblock, a -git build and another program named code from none.
        self.assertEqual(json.loads(files[live["same"]]), "spotify\tflathub:com.spotify.Client\tcask:spotify\taur:spotify")
        # The AUR can't be reached: its package stays with the program as the live search's file had it.
        os.makedirs(os.path.join(self.site, "search", live["v"]))
        for name, data in files.items():
            with open(os.path.join(self.site, "search", live["v"], name), "wb") as f:
                f.write(data)
        with open(os.path.join(self.site, "search", "live"), "w") as f:
            json.dump(live, f)
        kept, more = self.run_it("same-kept", env={**env, "AUR_META": os.path.join(self.dir, "nowhere")})
        self.assertEqual(kept["same"], live["same"])


sys.path.insert(0, os.path.dirname(SCRIPT))
import same_program as sp  # noqa: E402


class SameProgram(unittest.TestCase):
    def found(self, nix=(), flat=(), casks=(), aurs=()):
        return sp.groups([sp.nixpkgs(*a) for a in nix], [sp.flathub(*a) for a in flat], [sp.cask(*a) for a in casks], [sp.aur(*a) for a in aurs])

    def test_homepages(self):
        self.assertEqual(sp.homepage("https://www.Spotify.com/"), ("spotify.com", "spotify"))
        self.assertEqual(sp.homepage("http://www.mozilla.com/en-US/firefox/")[1], sp.homepage("https://www.mozilla.org/firefox/")[1])
        self.assertEqual(sp.homepage("https://example.co.uk/x/index.html"), ("example.co.uk/x", "example"))
        # A project on a code host is its owner and repository, not the host.
        self.assertEqual(sp.homepage("https://github.com/aome510/spotify-player/"), ("github.com/aome510/spotify-player", "github.com/aome510/spotify-player"))
        self.assertEqual(sp.homepage("https://github.com/aome510"), ("github.com/aome510", ""))
        self.assertEqual(sp.homepage("https://ada.github.io/tool/"), ("ada.github.io/tool", "ada.github.io/tool"))
        for u in ("", "javascript:alert(1)", "ftp://x.org", "https://localhost/", None):
            self.assertEqual(sp.homepage(u), ("", ""))

    def test_same_name_and_site(self):
        self.assertEqual(self.found(
            nix=[("spotify", "Spotify", "https://www.spotify.com/"), ("firefox", "Firefox", "http://www.mozilla.com/en-US/firefox/")],
            flat=[("com.spotify.Client", "Spotify", "https://www.spotify.com"), ("org.mozilla.firefox", "Firefox", "https://www.mozilla.org/firefox/")],
            casks=[("spotify", "Spotify", "https://www.spotify.com/"), ("firefox", "Mozilla Firefox", "https://www.mozilla.org/firefox/")],
            aurs=[("spotify", "https://www.spotify.com"), ("firefox-bin", "https://www.mozilla.org/en-US/firefox/new/")]),
            [["spotify", "flathub:com.spotify.Client", "cask:spotify", "aur:spotify"],
             ["firefox", "flathub:org.mozilla.firefox", "cask:firefox", "aur:firefox-bin"]])

    def test_same_address_and_title(self):
        # vscode and visual-studio-code: their names differ, their address and titles don't;
        # the AUR's -bin joins through the cask's name.
        self.assertEqual(self.found(
            nix=[("vscode", "Visual Studio Code", "https://code.visualstudio.com/")],
            flat=[("com.visualstudio.code", "Visual Studio Code", "https://code.visualstudio.com"), ("com.visualstudio.code-oss", "Code - OSS", "https://code.visualstudio.com")],
            casks=[("visual-studio-code", "Microsoft Visual Studio Code", "https://code.visualstudio.com/"), ("visual-studio-code@insiders", "Microsoft Visual Studio Code Insiders", "https://code.visualstudio.com/insiders/")],
            aurs=[("visual-studio-code-bin", "https://code.visualstudio.com/"), ("visual-studio-code-insiders-bin", "https://code.visualstudio.com/insiders")]),
            [["vscode", "flathub:com.visualstudio.code", "cask:visual-studio-code", "aur:visual-studio-code-bin"]])

    def test_a_similar_name_is_another_program(self):
        self.assertEqual(self.found(
            nix=[("spotify", "Spotify", "https://www.spotify.com/"), ("code", "", "https://github.com/just-every/code"), ("gimp", "GIMP", "https://www.gimp.org/"),
                 ("python313Packages.spotify", "", "https://www.spotify.com/")],
            casks=[("spotify-soloist", "Spotify Soloist", "https://developer.spotify.com/documentation/soloist"), ("gimp@dev", "GIMP development version", "https://www.gimp.org/")],
            # The same name, another project; the same site, another name; a -git build.
            aurs=[("code", "https://github.com/microsoft/vscode"), ("spotify-adblock", "https://www.spotify.com"), ("gimp-git", "https://www.gimp.org")]),
            [])
        # The same homepage alone isn't enough: a title of one word inside another isn't the same title.
        self.assertEqual(self.found(nix=[("notes", "Notes", "https://apps.example.org/notes")], casks=[("quick-notes", "Quick Notes", "https://apps.example.org/notes")]), [])

    def test_two_that_fit_as_well_are_neither(self):
        # Two Flathub apps fit nixpkgs' kate as well: neither joins it.
        self.assertEqual(self.found(
            nix=[("kate", "Kate", "https://kate-editor.org")],
            flat=[("org.kde.kate", "Kate", "https://kate-editor.org/"), ("org.kde.Kate", "Kate", "https://kate-editor.org/")]), [])
        # One fits better (its id's last part is the very name): it joins.
        self.assertEqual(self.found(
            nix=[("kate", "Kate", "https://kate-editor.org")],
            flat=[("org.kde.kate", "Kate", "https://kate-editor.org/"), ("org.kde.KateNightly", "Kate", "https://kate-editor.org/")]),
            [["kate", "flathub:org.kde.kate"]])

    def test_without_nixpkgs(self):
        self.assertEqual(self.found(
            flat=[("com.discordapp.Discord", "Discord", "https://discord.com/")], casks=[("discord", "Discord", "https://discord.com/")]),
            [["flathub:com.discordapp.Discord", "cask:discord"]])

    def test_carried(self):
        carried = sp.carry("spotify\tcask:spotify\taur:spotify\nfirefox\tcask:firefox")
        self.assertEqual(carried, {"spotify": "aur:spotify", "cask:spotify": "aur:spotify"})
        self.assertEqual(sp.groups([sp.nixpkgs("spotify", "Spotify", "https://www.spotify.com/")], [], [], [], carried), [["spotify", "aur:spotify"]])


if __name__ == "__main__":
    unittest.main()

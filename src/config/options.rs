//! Every nami file option with an example, for `nami options`, the docs and the JSON Schemas.

use super::*;

#[derive(Debug, Serialize)]
pub struct Option_ {
    pub key: &'static str,
    pub kind: &'static str,
    pub summary: &'static str,
    pub example: &'static str,
}

pub const OPTIONS: &[Option_] = &[
    Option_ {
        key: "packages",
        kind: "names, one to a line: a name, a name and a version, or a name with its own setup in { }",
        summary: "What to install, a name to a line, each imported at the top of the file. `from nixpkgs import firefox` is the catalog's (`nami search` finds names); a name alone is the newest. `firefox 150` is the newest 150.x, `python3 3.12.4` exactly that (`nami versions <name>` lists them). A package's own setup goes in `{ }` after its name: its files (`~/.gitconfig` in user.nami, `/etc/...` in system.nami), its desktop settings by schema (`org.gnome.TextEditor`), `login-shell true` (zsh, fish), `version`, and for a Python its packages (`with`). On namiOS, a program that needs the computer set up (`docker`, `steam`, `tailscale`) comes with that in system.nami; `exclude setup` in its `{ }` leaves it out (`nami info docker` lists it). What's no one package's goes in the file's own `files`, `settings`, `environment`...; services are in `services`. The sources to import from: `nixpkgs`; `nami` for what only nami has, such as a set of packages and settings (`namios-base`, `printing`); `flathub`, apps installed with Flatpak for you alone (user.nami); `aur`, built here; `pypi`, `npm`, `crates`, `go`, `gem`, `dotnet`, `hackage` and `luarocks`, a registry's command-line tools, built here; `swift` (`from swift import github.com/nicklockwood/SwiftFormat as swiftformat`), a Swift package's programs; `conda`, conda-forge's packages; `github` (`from github import sharkdp/bat`), `gitlab` and `forgejo` (`codeberg.org/owner/repo`), prebuilt programs from a repository's releases; `github.com/owner/repo`, community packages; a folder (`./packages`). On a Mac, `cask` is an app from Homebrew's casks, put in Applications, in nami Apps; `formula` a command-line tool from Homebrew's formulae; `appstore` an App Store app, by its name in lowercase with hyphens (`final-cut-pro`) or its id (user.nami). Linux leaves these three out. `as` gives one another name: `from flathub import org.gimp.GIMP as gimp`. `bundle:github:<owner>/<repo>` (or `bundle:https://<folder>`), written as it is, is an app made with `nami bundle`, with the `key` its updates are signed with. An entry ending in .nami is a setup of your own: a file next to this one (`./work.nami`), or one in a git repo (`github:owner/repo/gaming.nami`, `@ref` for a branch or tag; `git+https://host/repo.git@v2#gaming.nami`), pinned in nami.lock the first time (`nami layers --update` moves it). What a setup says goes underneath this file: sets joined, settings merged, and where both say something, this file wins. A file builds on one setup at most. `nami show --flat` prints it all, each line with the file it came from.",
        example: r#"from nixpkgs import {
	python3
	openssh
	gnome-text-editor
}
from aur import google-chrome

system laptop {
	packages {
		google-chrome
		./work.nami
		python3 3.12
		openssh {
			/etc/ssh/sshd_config.d/10-nami.conf `
				PasswordAuthentication no
				`
		}
		gnome-text-editor {
			org.gnome.TextEditor {
				show-line-numbers true
			}
		}
	}
}"#,
    },
    Option_ {
        key: "format",
        kind: "1",
        summary: "The nami file format the file is written in, for any nami file. Without it, a file is format 1, the only one yet. A later nami that reads files differently will write a higher number, and a nami that doesn't know it says so (`this file needs a newer nami: nami self-update`) instead of reading it wrong.",
        example: r#"from nixpkgs import htop

system {
	format 1
	packages {
		htop
	}
}"#,
    },
    Option_ {
        key: "on (user.nami, a block)",
        kind: "a system (macos, linux), a processor (arm, x86), both, or host and a computer's name; then a block",
        summary: "Lines for some computers, directly inside `user`, `system`, `project` or `package`: `on macos`, `on linux arm`, `on x86`, `on host laptop`. The block takes the same keys as the block it's in and only adds to it: sets are united, blocks are merged, and a key given two different values, on a computer where both apply, is an error that names both lines. There's no else, and no `on` in an `on`. Every `on` block is checked on every computer.",
        example: r#"from nixpkgs import {
	ripgrep
	wl-clipboard
}
from cask import rectangle

user ada {
	packages {
		ripgrep
	}
	on macos {
		packages {
			rectangle
		}
	}
	on linux {
		packages {
			wl-clipboard
		}
	}
	on host laptop {
		environment {
			SCALE "2"
		}
	}
}"#,
    },
    Option_ {
        key: "unfree",
        kind: "true or false",
        summary: "Whether software that isn't free (Steam, Spotify, Discord, ...) may be installed. Allowed unless this is false; such apps are built on your computer, since the binary cache doesn't carry them.",
        example: r#"system {
	unfree false
}"#,
    },
    Option_ {
        key: "replace",
        kind: "package and the package that takes its place",
        summary: "Swap a library in every package that uses it, without building them again: a fixed libpng, the day the fix is out. The replacement is a package file (`extends libpng` with `patches`) or another package of the catalog. Each package that uses the library is copied with the old library's path written over by the new one's; nami refuses when the new one lacks a soname or a symbol the old had (that needs building again). In one package only: `replace { libpng ./libpng-fix }` in that package's own setup. Apply says where it replaced it.",
        example: r#"system {
	replace {
		libpng "./packages/libpng-fix"  // a package file: extends: libpng, with a patch
	}
}"#,
    },
    Option_ {
        key: "updates (system.nami)",
        kind: "auto or manual",
        summary: "Whether the computer installs updates by itself. `auto`, the default: once a day nami gets the newest catalog and the newest nami, then the system's apps (on namiOS, a new version of the system for the next start; the version before stays in the boot menu). `manual`: only when someone asks: Update Now in Settings › Updates on namiOS, Update All in the nami app's Apps › Installed on another distribution, or `nami os-update` as root. On namiOS `manual` keeps nami-update.timer off; on another distribution nami adds the timer, or takes it away, when the file is applied.",
        example: r#"system {
	updates manual
}"#,
    },
    Option_ {
        key: "cleanup",
        kind: "a duration (30d), off, or { older-than, keep }",
        summary: "When old changes, and the app versions only they use, are removed by themselves. A change stays after the next one replaces it, so `nami undo` is instant; once it's older than this, it goes, with the files in /nix/store nothing else uses. The current change and the 3 newest always stay, whatever their age. Unset, it's 30 days; `off` keeps old changes until `nami gc`; `cleanup { older-than 90d keep 5 }`, each on its line, says both. In user.nami it's for your own changes, in system.nami for the computer's (on namiOS, the versions in the boot menu: the one running and the one before it always stay). It runs with the daily update, and when you next use nami. When the disk with /nix has less than 10% or 5 GB free, old changes go early, by the same rules but whatever their age. Settings › Storage has the same choice.",
        example: r#"system {
	cleanup 7d
}"#,
    },
    Option_ {
        key: "history",
        kind: "number",
        summary: "How many changes to keep in history, to go back to: after each apply, older ones go (the current one always stays). `keep-generations` is its old name, which works until nami 1.0.",
        example: r#"system {
	history 10
}"#,
    },
    Option_ {
        key: "caches",
        kind: "a list, each { url, key }",
        summary: "Extra binary caches to download from before building, such as one you fill with `nami push`.",
        example: r#"system {
	caches [
		{
			url "https://cache.example.org"
			key "me-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY="
		}
	]
}"#,
    },
    Option_ {
        key: "keep",
        kind: "a folder, or an https:// address",
        summary: "Where nami keeps a copy of everything you have from outside nixpkgs, each file named by its sha256: Flathub apps and their runtimes at the commits nami.lock has, release files, source downloads, AUR and registry packages, casks' downloads, formulae's bottles and the .deb, .rpm and AppImage files you install. Applies and installs add to it as they download, and `nami keep` adds what nami.lock has now. `nami apply --locked` then takes each file from here before its website, so the same setup comes back after the website has moved on or is gone, offline too; `nami keep --check` lists what isn't in it. A folder (another disk, a network share) is written and read; an https:// address is that folder served, and only read. Unset, nothing is kept.",
        example: r#"system {
	keep /mnt/backup/nami
}"#,
    },
    Option_ {
        key: "environment",
        kind: "NAME \"value\"",
        summary: "Environment variables: in your user.nami, for your shells and your desktop session; in system.nami or a package.nami, for everyone's logins and desktop, on a computer nami made. A value may use the login's variables: `$HOME`, `$XDG_RUNTIME_DIR`.",
        example: r#"system {
	environment {
		EDITOR "nvim"
		PAGER "less -R"
		SSH_AUTH_SOCK "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent.ssh"
	}
}"#,
    },
    Option_ {
        key: "aliases (user.nami)",
        kind: "name \"command\"",
        summary: "Shell aliases for bash, zsh and fish.",
        example: r#"user ada {
	aliases {
		ll "ls -la"
		gs "git status"
	}
}"#,
    },
    Option_ {
        key: "namios (user.nami)",
        kind: "settings",
        summary: "namiOS's desktop, read as the file changes: `dock` (`on`, `size`: small, medium or large, or the icons' size in pixels (24 to 96), `magnification`: off, small or large, `position`: bottom, left or right, `hide`, `open-apps`, `pinned`: apps by their menu entry's name), `all-apps folders:` (All Apps' folders, each a `name` and its `apps` by their menu entry's name), `controls` (Control Center's tiles in their order, each followed by its size, `small`, `medium` or `large`, where it has another than its own: namiOS's, such as `wifi`, `sound` and `windows`, a component with a `control-center-tile` by its folder's name, and `components`, every component that no line names), `agent` (the AI agent that designs in Settings › Desktop: claude, codex, gemini, opencode, goose, qwen, vibe, pi, copilot, cursor, grok or kiro; any other that speaks the Agent Client Protocol by its command, in quotes), `minimize`: genie or scale, and `backups` (your home every hour, to go back in time: `on`, true by itself; `to`: `disk:<label>` or a folder, also there; `leave-out`: folders, or names and patterns anywhere, in place of the usual caches and the Trash; `nami backup status` says what it does).",
        example: r#"user ada {
	namios {
		dock {
			on true
			size "medium"
			position "bottom"
			pinned [
				firefox
				org.gnome.Nautilus
			]
		}
		controls {
			wifi
			bluetooth
			sound
			windows medium
			components
		}
		agent codex
		minimize "genie"
	}
}"#,
    },
    Option_ {
        key: "shell (user.nami)",
        kind: "bash, zsh or fish, each its lines",
        summary: "Lines run at the end of your shell's startup, in interactive shells: prompts, plugins, tools' init lines. `nami_share <path>` finds an installed package's share/<path>. The lines of the package folders you list add up with yours: theirs run first, then your own.",
        example: r#"user ada {
	shell {
		zsh `
			eval "$(starship init zsh)"
			source "$(nami_share zsh-autosuggestions/zsh-autosuggestions.zsh)"
			`
	}
}"#,
    },
    Option_ {
        key: "login-shell (user.nami)",
        kind: "zsh | fish",
        summary: "The shell your terminals open: their bash hands over to it, without root or chsh. A bash you start from it stays bash, and while it isn't installed nothing changes.",
        example: r#"from nixpkgs import zsh

user ada {
	packages {
		zsh {
			login-shell true
		}
	}
}"#,
    },
    Option_ {
        key: "keep-settings (user.nami)",
        kind: "true | false (true unless said)",
        summary: "Whether a program's settings file goes into your setup by itself. When a program nami knows is installed and writes its settings file (zed-editor's `~/.config/zed/settings.json`), the next apply or the daily update moves the file into the home/ folder beside your nami file and links it back. `false` turns that off: the program's files stay where it wrote them. Files already in home/ stay linked, and `nami home adopt <file>` still keeps the files you name.",
        example: r#"from nixpkgs import zed-editor

user ada {
	packages {
		zed-editor
	}
	keep-settings false
}"#,
    },
    Option_ {
        key: "with (packages: python3)",
        kind: "names of Python packages",
        summary: "A Python with its packages, as nixpkgs' python3.withPackages makes one: `python3 -c 'import numpy'` works, `pip list` lists them, and their programs (django-admin) are on PATH. Under a Python in packages (python3, python313), with `version` for its line (3.13). The packages are that Python's own set in the catalog (python313Packages), with the Python packages each needs, so every one is made for that very interpreter. pip comes with it. In any nami file: your apps, the computer's, or a project's tools.",
        example: r#"from nixpkgs import python3

system {
	packages {
		python3 {
			version "3.13"
			with {
				numpy
				requests
				django
			}
		}
	}
}"#,
    },
    Option_ {
        key: "files (user.nami: settings)",
        kind: "path { settings }",
        summary: "A file in your home (in user.nami every file is ~/...), as settings written in its own format, picked from the file name: .json, .toml, .yaml, .ini/.conf, gitconfig, .env.",
        example: r#"from nixpkgs import git

user ada {
	packages {
		git {
			~/.gitconfig {
				user {
					name "Ada"
					email "ada@example.org"
				}
				init {
					defaultBranch "main"
				}
			}
		}
	}
}"#,
    },
    Option_ {
        key: "files (user.nami: text)",
        kind: "path and its text",
        summary: "A file with exactly this text, for a format nami doesn't write itself (a vimrc, a script, Lua, KDL...). JSON, TOML, YAML, INI and gitconfig files are always settings in `{ }`, never text; to keep one byte for byte, put it in your repo and give the file `source ./...`.",
        example: r#"user ada {
	files {
		~/.vimrc `
			set number
			syntax on
			`
	}
}"#,
    },
    Option_ {
        key: "files (user.nami: source)",
        kind: "path { source ./path }",
        summary: "A file or folder from next to your nami file, linked at this path. A file in the home/ folder beside your nami file needs no line: it's linked at the same path in your home (`home/.gitconfig` at `~/.gitconfig`). A `source` line is for a file whose name differs from its place, or one file in two places, and it wins over home/ for its path.",
        example: r#"user ada {
	files {
		~/.config/nvim {
			source "./dotfiles/nvim"
		}
	}
}"#,
    },
    Option_ {
        key: "settings",
        kind: "schema { key value }",
        summary: "Desktop settings (GNOME and other GSettings apps), applied with gsettings. Keys you remove are reset to their defaults; rollback restores earlier values. In system.nami they're what everyone starts with (each person can still change theirs); in user.nami, yours. A tuple or a dictionary is GVariant text, after `gvariant`; a relocatable schema takes its path, `schema:/path/`. On a Mac, in user.nami: preferences by bundle identifier, or NSGlobalDomain, each text, true/false or a number. A key you remove gets the value it had before, unless something else changed it since.",
        example: r#"user ada {
	settings {
		org.gnome.desktop.interface {
			color-scheme "prefer-dark"
			clock-format "24h"
		}
		org.gnome.desktop.wm.preferences {
			num-workspaces 4
		}
		org.gnome.desktop.input-sources {  // GVariant text, for types other than text, numbers and lists
			sources gvariant "[('xkb', 'us'), ('xkb', 'dk')]"
		}
	}
	on macos {
		settings {
			com.apple.dock {
				autohide true
				autohide-delay 0.0
			}
		}
	}
}"#,
    },
    Option_ {
        key: "environment (user.nami: secret)",
        kind: "NAME secret \"...\"",
        summary: "An environment variable whose value is a secret, encrypted right in the file (write it plain, `secret \"hunter2\"`, and `nami secret seal` encrypts it; see `nami secret`). It's decrypted into private files of yours on apply, never into the store.",
        example: concat!(r#"user ada {
	environment {
		GITHUB_TOKEN secret ""#, sealed_example!(), r#""
	}
}"#),
    },
    Option_ {
        key: "files (user.nami: secret)",
        kind: "path secret \"...\", settings with secrets in them, or path { content, mode }",
        summary: "A file with a secret in it (the whole file, or a setting in it), written for you alone (mode 0600, or the mode you give), never into the store.",
        example: concat!(r#"user ada {
	files {
		~/.config/rclone/rclone.conf {
			s3 {
				type "s3"
				secret_access_key secret ""#, sealed_example!(), r#""
			}
		}
		~/.ssh/id_ed25519 {
			content secret ""#, sealed_example!(), r#""
			mode "0600"
		}
	}
}"#),
    },
    Option_ {
        key: "files (user.nami: mutable)",
        kind: "path { mutable true, and content or source }",
        summary: "A normal, editable copy instead of a read-only link, for apps that save their own settings. Your edits are kept unless nami file changes the file.",
        example: r#"user ada {
	files {
		~/.config/Code/User/settings.json {
			mutable true
			content {
				editor.fontSize 14
			}
		}
	}
}"#,
    },
    Option_ {
        key: "files (user.nami: options)",
        kind: "path { content or source, mode, owner, group, mutable, reload, restarts }",
        summary: "A file's options, the same in every nami file, for a file in a home and one in /etc. They're options only with `content` (what it says: text or settings) or `source` (a file or folder next to the nami file), so a settings file can still have a `mode` key of its own. `mode` is its permissions (\"0640\"); a file in your home with a mode is written in place, as one with a secret is. `owner` and `group` are for the computer's files (in /etc or /run, with a secret in them). `mutable true` is for a file in a home that apps may change. `reload` and `restarts` are for the computer's files, when nami changes one (see files (reload, restarts)). A key a file can't have where it is is refused, saying where it goes.",
        example: r#"user ada {
	files {
		~/.netrc {
			content `
				machine example.org login ada password hunter2
				`
			mode "0400"
		}
		~/.config/app/config.yaml {
			content {
				theme "dark"
			}
			mode "0600"
		}
	}
}"#,
    },
    Option_ {
        key: "files (user.nami: a program's path)",
        kind: "{program.<command>} in a file's text or settings",
        summary: "`{program.gopls}` in a file nami writes (text, settings, `content`) is that program's path in the profile of the file's packages ~/.local/state/nami/profile/bin/gopls for your user.nami, /nix/var/nami/profiles/default/bin/gopls for system.nami. The path stays the same from one change to the next. For a setting that needs a full path; a plain name works where the program looks in PATH. Files nami links or copies (home/'s, `source`) stay byte for byte, and `${program.x}` is left alone.",
        example: r#"user ada {
	files {
		~/.config/zed/settings.json {
			lsp {
				gopls {
					binary {
						path "{program.gopls}"
					}
				}
			}
		}
	}
}"#,
    },
    Option_ {
        key: "services (package)",
        kind: "name, or unit.type",
        summary: "Run the systemd unit a package ships (lib/systemd/system/<name>.service; a template's instance as name@instance), enabled and started. The package is installed with it. In system.nami it's the computer's; in your user.nami it's yours (systemctl --user). Named whole (`cups.socket`, `pipewire-pulse.socket`), it's that unit, from whichever installed package brings it; in system.nami, `per-person true` in its `{ }` turns it on for each person, as they log in. Needs systemd; on a Mac launchd runs the unit when it can, and `macos` gives a command for one it can't.",
        example: r#"system {
	services {
		syncthing@ada
		cups.socket
	}
}"#,
    },
    Option_ {
        key: "services (package, changed)",
        kind: "name { enable, package, environment, after, restart, user }",
        summary: "A package's unit with changes (written as a drop-in). `package` when the unit isn't named after its package; `enable false` installs it without starting it. Named whole (`ssh.service`), it can be a unit of the distribution: the changes are a drop-in, and nami never starts or stops it.",
        example: r#"system {
	services {
		tailscaled {
			package "tailscale"
			environment {
				PORT "41641"
			}
			restart "always"
		}
	}
}"#,
    },
    Option_ {
        key: "services (your own)",
        kind: "name { run, script, at, user, environment, after, restart, dir, description, systemd }",
        summary: "Your own service. `run` is the command line; a command's name is looked up in your packages, then the system profile, then /usr/bin and the like. System services run as a fresh user with /var/lib/<name> for data unless `user` names one. Restarts on failure unless `restart` says otherwise. Changing it restarts it; removing it stops it.",
        example: r#"system {
	services {
		myapp {
			run "myapp-server --port 8080"
			environment {
				RUST_LOG "info"
			}
			after {
				network-online.target
			}
			user "myapp"
		}
	}
}"#,
    },
    Option_ {
        key: "services (script, timer)",
        kind: "name { script, at }",
        summary: "A service whose command is several lines: `script` runs them with bash -e (instead of `run`). `at` starts it on a schedule (systemd's OnCalendar: daily, weekly, *-*-* 04:00) through a timer, instead of at boot; it isn't restarted after it finishes.",
        example: r#"system {
	services {
		backup {
			script `
				cd /srv
				tar czf /backup/srv.tgz .
				`
			at "daily"
		}
	}
}"#,
    },
    Option_ {
        key: "services (macos)",
        kind: "name { macos { the service's own keys } }",
        summary: "Settings for a Mac alone, where launchd runs the services they replace the service's own there (`environment` and `systemd` add to its own), and Linux leaves them out. For a package whose unit a Mac can't run (most ship theirs for Linux only), `run` or `script` here gives the command.",
        example: r#"system {
	services {
		syncthing.service {
			macos {
				run "syncthing serve --no-browser"
			}
		}
	}
}"#,
    },
    Option_ {
        key: "services (systemd keys)",
        kind: "name { systemd { Unit, Service, Install, Timer or Socket { Key value } } }",
        summary: "Any other systemd setting, written word for word into the unit (or a package unit's drop-in); a list for a key that repeats. Your own User= or Restart= replaces nami's default; Install's WantedBy replaces the default target. A Timer with a time (OnBootSec, OnUnitActiveSec) starts the service without `at`. A Socket (ListenStream) makes <name>.socket, which starts the service at its first connection.",
        example: r#"system {
	services {
		backup {
			script "restic backup /home"
			systemd {
				Service {
					Type "oneshot"
					Nice 10
					IOSchedulingClass "idle"
				}
				Unit {
					Before ["sleep.target"]
				}
			}
		}
	}
}"#,
    },
    Option_ {
        key: "services (its files)",
        kind: "name { /etc/path and its text, settings or source }",
        summary: "A service's own files go under it, written as files are (text, settings in the file's own format, or a file from your repo); the service restarts when nami changes one. An app's setup goes under what turns it on: a service's here, a program's under its package. An entry with only files is on.",
        example: r#"system {
	services {
		adguardhome {
			/etc/adguardhome.yaml {
				dns {
					port 53
				}
			}
		}
		myapp {
			run "myapp-server --config /etc/myapp/config.toml"
			/etc/myapp/config.toml {
				port 8080
			}
		}
	}
}"#,
    },
    Option_ {
        key: "files",
        kind: "/etc/path and its text, settings or source",
        summary: "In system.nami: files under /etc, written as a person's are: text word for word, settings in the file's own format, or a file or folder from next to the nami file. A file already there is kept as <file>.nami-backup and comes back when you remove the entry. /etc/passwd, shadow, sudoers, fstab and the like are refused.",
        example: r#"system {
	files {
		/etc/ssh/sshd_config.d/10-nami.conf `
			PasswordAuthentication no
			`
		/etc/myapp/config.toml {
			port 8080
		}
	}
}"#,
    },
    Option_ {
        key: "files (mode)",
        kind: "/etc/path { content or source, mode }",
        summary: "A file with its own permissions (default 0644), owned by root.",
        example: r#"system {
	files {
		/etc/sudoers.d/90-ops {
			content `
				%ops ALL=(ALL) ALL
				`
			mode "0440"
		}
	}
}"#,
    },
    Option_ {
        key: "files (secret)",
        kind: "/etc/path or /run/path { content, owner, group, mode }, with a secret in it",
        summary: "On a computer nami made: a file with a secret in it (the whole file, or a setting in it). It's decrypted with the computer's own key as the computer starts, into /run (memory, never the disk or the store): root's alone (0600; 0400 in /run/nami/secrets), or `owner`/`group`/`mode`'s. An /etc path links to it. A file under /run without a secret is written as the computer starts too (0644 unless `mode` says). Wi-Fi networks: `wifi`.",
        example: concat!(r#"system {
	files {
		/run/nami/secrets/backup-token {
			content secret ""#, sealed_example!(), r#""
			owner "backup"
			mode "0400"
		}
	}
}"#),
    },
    Option_ {
        key: "files (reload, restarts)",
        kind: "/etc/path or /run/path { content or source, reload, restarts }",
        summary: "What to run when nami changes the file on a running computer (`nami apply`), so what reads it sees the change: `reload` a command (or a list), `restarts` a unit (or a list), restarted if it's running (`restart` before, which still works until nami 1.0; a service's own `restart` is when systemd starts it again). Not as the computer starts: everything starts with the new files then. When a package's file gives a file with these and yours gives just its text or settings, yours is its `content`: the two contents merge (settings key by key, text replaced) and the options stay; that's how `tailscale` in `packages` and your /etc/tailscale/up.conf go together.",
        example: r#"system {
	files {
		/etc/ssh/sshd_config.d/10-nami.conf {
			content `
				PasswordAuthentication no
				`
			restarts {
				sshd.service
			}
		}
		/etc/NetworkManager/conf.d/90-dns.conf {
			content {
				main {
					dns "default"
				}
			}
			reload {
				"nmcli general reload"
			}
		}
	}
}"#,
    },
    Option_ {
        key: "wifi",
        kind: "name { password, ssid, security, hidden, autoconnect, identity, eap, phase2 }",
        summary: "On a computer nami made: Wi-Fi networks, by name. With a password (a `secret \"...\"`) it's WPA2 or WPA3, without one it's open; a company's is `security enterprise` with `identity` and `password` (`eap` peap or ttls, `phase2:` mschapv2 or pap); `security sae` is WPA3 only. Each is a NetworkManager connection in /run/NetworkManager/system-connections (root's alone), its password opened with the computer's key as it starts; `nami apply` tells NetworkManager at once. `ssid` when the network's name isn't the entry's, `hidden true`, `autoconnect false`.",
        example: concat!(r#"system laptop {
	wifi {
		home {
			password secret ""#, sealed_example!(), r#""
		}
		cafe { }
		office {
			security "enterprise"
			identity "ada"
			password secret ""#, sealed_example!(), r#""
		}
	}
}"#),
    },
    Option_ {
        key: "tailscale",
        kind: "tailscale in packages, and /etc/tailscale/up.conf { set, up } in files",
        summary: "On a computer nami made: Tailscale, with nami's setup for it. Without settings, `sudo tailscale up` logs in in the browser. Its settings are a file, /etc/tailscale/up.conf: `set` holds `tailscale set` flags (hostname, operator, ssh, accept-routes, exit-node, advertise-exit-node, advertise-routes, ...), applied at every start and when `nami apply` changes them, without logging in again; `up` the flags only `tailscale up` takes (login-server, advertise-tags). An auth key in /run/nami/secrets/tailscale-auth-key (a secret) logs it in by itself the first time it starts. An exit node or subnet router also lists tailscale-router (IP forwarding). MagicDNS names resolve through systemd-resolved, as on Ubuntu.",
        example: concat!(r#"from ../packages import tailscale

system laptop {
	packages {
		tailscale
	}
	files {
		/etc/tailscale/up.conf {
			set {
				operator "ada"
				ssh true
				accept-routes true
			}
		}
		/run/nami/secrets/tailscale-auth-key secret ""#, sealed_example!(), r#""
	}
}"#),
    },
    Option_ {
        key: "environment (project secret)",
        kind: "NAME secret \"...\"",
        summary: "In a project's project.nami: an environment variable that's a secret, encrypted right in the file. `nami shell`, `run`, `env` and `up` decrypt it with your key, into their environment only. A service's `environment` and `exports` take them too.",
        example: concat!(r#"project shop {
	environment {
		STRIPE_KEY secret ""#, sealed_example!(), r#""
	}
}"#),
    },
    Option_ {
        key: "packages (project: sets)",
        kind: "an entry ending in .nami: a path, or a file in a git repo",
        summary: "In a project's project.nami: the set it builds on (one; that set can list another), shared by a team: a file in the repo (`./nami/common.nami`), or one in a git repo (`github:owner/repo/node.nami[@ref]`, `git+https://host/repo.git@ref#node.nami`). Their packages, env, tasks and services are the project's too; lists are joined, settings merged, and where both say something, the project's own file wins. A set from a repo is pinned to a commit in the project's nami.lock the first time (nami says which), so whoever clones the project gets the same; `nami layers --update` (or `nami shell --upgrade`) moves it, and `--locked` refuses one that isn't pinned. In a repo's set, ./paths and names are its repo's; tasks and services run in the project's folder. A set from a repo can't bring secrets: they go in the project's own file. `nami hook` uses only what's pinned and fetched.",
        example: r#"from nixpkgs import nodejs

project shop {
	packages {
		github:acme/dev/node-service.nami
		nodejs 22
	}
}"#,
    },
    Option_ {
        key: "tasks (project)",
        kind: "name \"command\", or name { run, description, depends, inputs, outputs }",
        summary: "In a project's project.nami: its commands, run by name with the project's tools: `nami run build`. `depends` are the tasks that run first, each once. `inputs` are the files the command reads and `outputs` those it makes: paths from the project's folder, or globs (`src/**`, `*.toml`, `\"src/*.{ts,tsx}\"`). A task with `inputs` is up to date, and isn't run, when its outputs exist and nothing changed since its last successful run: the inputs' content, the command and its arguments, the project's environment and tools, and what its dependencies made. `nami run --force build` runs it anyway. A task without `inputs` always runs, and so does one that depends on it, unless that one lists its `outputs`. Files that git ignores are left out where a glob covers them; a pattern that names one, or its folder, includes it.",
        example: r#"from nixpkgs import {
	cargo
	rustc
}

project shop {
	packages {
		cargo
		rustc
	}
	tasks {
		build {
			run "cargo build --release"
			inputs {
				src/**
				Cargo.lock
			}
			outputs {
				target/release/shop
			}
		}
		test {
			run "cargo test"
			depends {
				build
			}
		}
	}
}"#,
    },
    Option_ {
        key: "services (project, files)",
        kind: "an imported name, alone or with { version, port, ports, args, environment, exports... }",
        summary: "In a project's project.nami: what it needs running while you work on it, started by `nami up` (`-d`: in the background) and stopped by `nami down`; no root or systemd. nami has postgres, mysql (MariaDB), redis and mailpit: `from nami import postgres`. One of your own is a file in the project, imported by its name: `from ./services import testdb` is ./services/testdb.nami (`nami new . --from postgres` copies nami's there to change). Their data, sockets and logs are in the project's .nami folder. What they give the project (DATABASE_URL, PGHOST, REDIS_URL, SMTP_PORT, ...) is in `nami shell`, `nami run` and `nami env`. `version` picks their package's version; any other key changes theirs.",
        example: r#"from ./services import {
	postgres
	redis
	mailpit
}

project shop {
	services {
		postgres
		redis {
			version "7"
		}
		mailpit {
			port 2525
		}
	}
}"#,
    },
    Option_ {
        key: "services (project, your own)",
        kind: "name { run, environment, dir, port, ports, ready, ready-timeout, restart, as-root, init, exports, stop-signal, packages }",
        summary: "A project's own process, run like a service file's: `run` with the project's tools and environment, in the project's folder (or `dir`). `ready` is a command that succeeds once it's ready (else its ports answering is), within `ready-timeout` (3 minutes; `10m`, `600`); it's restarted when it ends, after 1s, 2s, 4s, ... up to 30s (`restart on-failure` only when it fails, `restart no` never); `as-root no`: it won't run as root, so as root nami runs it as nobody; `init` runs once, before its first start; `exports` are variables it gives the project. {state} (its folder in .nami), {sockets} (a short folder for its unix sockets), {port}, {port.<name>}, {project} and {project.dir} are filled in. A second postgres is a copy of its service file by another name (./services/testdb.nami).",
        example: r#"from ./services import testdb

project shop {
	services {
		worker {
			run "npm run worker"
			environment {
				QUEUE "default"
			}
		}
		testdb {
			port 5433
		}
	}
}"#,
    },
    Option_ {
        key: "desktop",
        kind: "the name of a package that provides one, or several in { }",
        summary: "A namiOS computer, made with `nami usb` (system.nami): the desktops to pick from on its login screen. The first is the default. Each is a package that provides one (nami's niri-desktop, namios-desktop); picked here, it needn't be in `packages` as well. None: a computer with a text console, like a server.",
        example: r#"from nami import {
	base
	niri-desktop
}

system laptop {
	packages {
		base
	}
	desktop niri-desktop
}"#,
    },
    Option_ {
        key: "provides (package.nami)",
        kind: "desktop, compositor, shell, lock-screen, notifications, login-screen, kernel or distribution, each { what it needs }",
        summary: "In a package.nami: the roles this package fills. system.nami picks a `desktop`, `login-screen` or `kernel` by its package's name; the other packages that provide one are left out with all they bring. A `desktop` is a package that lists what it's made of, and needs each of four roles filled once, by itself or by a package it lists: `compositor` (`session`: the <name> of its wayland-sessions/<name>.desktop; `unit`: the systemd user unit its session starts, if it has one of its own), `shell` (`service`: the systemd user service that runs the bar and launcher), `lock-screen` (`command`: what locks the screen) and `notifications` (it owns org.freedesktop.Notifications). `desktop` and `notifications` take nothing. The four roles are unstable: a later nami may change them. A `login-screen` says its systemd `service`, and a `kernel` its `package-set` in the catalog (linux_zen). A `distribution` is whose computer it is, on the boot menu and in os-release: its `id`, `name` and `homepage`.",
        example: r#"from nixpkgs import {
	hyprland
	hyprlock
	mako
	waybar
}

package my-tool {
	provides {
		desktop
		compositor {
			session "hyprland"
		}
		shell {
			service "waybar"
		}
		lock-screen {
			command "hyprlock"
		}
		notifications
	}
	packages {
		hyprland
		hyprlock
		mako
		waybar
	}
}"#,
    },
    Option_ {
        key: "compositor / shell / lock-screen / notifications (system.nami)",
        kind: "the name of a package that provides it, in the desktop's block",
        summary: "`desktop <package> { shell <package> }`: the package for one of the desktop's four roles, in place of the desktop's own, which is left out with all it brings. It needn't be listed as well. When the one left out filled other roles too, those need a package: the new one's, or one picked here (nami check says which). Unstable: a later nami may change the roles.",
        example: r#"from nami import {
	namios-base
	namios-desktop
}
from ./packages import dux

system laptop {
	packages {
		namios-base
	}
	desktop namios-desktop {
		shell dux
	}
}"#,
    },
    Option_ {
        key: "login-screen",
        kind: "the name of a package that provides one",
        summary: "The login screen, when it isn't the one the computer's packages bring: namios-greeter (namiOS's own) or gdm, or a package that provides one. It needn't be listed as well, and the others are left out. Left out, it's the one listed nearest this file; listed as near, the file must say (nami check asks).",
        example: r#"from nami import {
	niri-desktop
	namios-greeter
}

system laptop {
	packages {
		niri-desktop
	}
	login-screen namios-greeter
}"#,
    },
    Option_ {
        key: "kernel",
        kind: "the name of a package that provides one",
        summary: "The kernel, when it isn't nixpkgs' default: kernel-zen, kernel-xanmod or kernel-xanmod-latest, or a package that provides one. It needn't be listed as well. Drivers built for a kernel (nvidia's) come built for it.",
        example: r#"from nami import {
	base
	kernel-zen
}

system laptop {
	packages {
		base
	}
	kernel kernel-zen
}"#,
    },
    Option_ {
        key: "users",
        kind: "name { admin, name, password, groups, ssh-key, login-shell, child, hours, exclude }",
        summary: "Who can log in. Made from a config repo (`nami usb github:you/nami-config`, or a clone of it), the first admin gets the repo's user.nami at their first login, as `nami apply <repo>` gives it; anyone else runs that with their own repo. Without `password` (a hash from `mkpasswd`), `nami usb` asks for one. `groups` are more groups they're in, as `usermod -aG` would put them (`docker`: docker without sudo). `ssh-key` is the key they log in with from another computer, the line of their .pub file, or a list of them (the `ssh-server` package lets them in). `login-shell` is the shell their terminals and SSH logins open, `zsh` or `fish` (default: bash); its package goes under `packages`. With no users, `nami usb` asks for one (an admin). `child true` is a child (parental controls, the parental-controls package that graphical-base lists): no sudo, and no apps of their own (the computer's are theirs, an admin chooses them); `hours` is when they may use the computer (they log in only then, and their session ends when the hours do), `exclude` the apps they can't use (off their menu).",
        example: r#"system {
	users {
		ada {
			admin true
			name "Ada"
			groups {
				docker
			}
		}
		sam {
			child true
			hours "07:00-20:00"
			exclude {
				discord
				steam
			}
		}
	}
}"#,
    },
    Option_ {
        key: "hostname / timezone / language / keyboard",
        kind: "text",
        summary: "The computer's name, time zone, language (a locale) and keyboard layout. Left out, the name is `nami`, and the rest are those of the computer `nami usb` runs on (else UTC, en_US.UTF-8 and us).",
        example: r#"system laptop {
	timezone Europe/Copenhagen
	language da_DK.UTF-8
	keyboard dk
}"#,
    },
    Option_ {
        key: "services (a package's unit, by its whole name)",
        kind: "unit.type, or unit.type { per-person true }",
        summary: "How a package runs on the computer, in its package.nami (used whenever the computer has that package). A service named whole (`cups.socket`, `docker.service`) is a unit the packages bring, turned on where its [Install] says (as `systemctl enable`); with `per-person true` in its `{ }`, each person's own, as they log in.",
        example: r#"package cups {
	services {
		cups.socket
		pipewire.socket {
			per-person true
		}
	}
	files {
		/etc/tmpfiles.d/cups.conf `
			d /var/spool/cups 0710 root lp -
			`
	}
}"#,
    },
    Option_ {
        key: "files (package.nami: a systemd unit)",
        kind: "/etc/systemd/system/<name> and its text",
        summary: "A service a package needs and doesn't bring, where systemd looks for it: /etc/systemd/system/<name>, each person's at /etc/systemd/user/<name> (started as they log in), or a change to one as a drop-in (/etc/systemd/system/gdm.service.d/nami.conf). Turn it on in `services`.",
        example: r#"package my-tool {
	services {
		avahi-daemon.service
	}
	files {
		/etc/systemd/system/avahi-daemon.service `
			[Unit]
			Description=Avahi mDNS/DNS-SD Stack
			[Service]
			ExecStart=/run/current-system/sw/bin/avahi-daemon --syslog
			[Install]
			WantedBy=multi-user.target
			`
	}
}"#,
    },
    Option_ {
        key: "files (package.nami: made by a script)",
        kind: "path { script, tools }",
        summary: "A file or folder worked out from what's installed, as the system is put together: a shell script writes it to $out ($packages every package's folder; coreutils, grep, sed and find to hand). `tools` are packages whose programs it runs, fetched for that and not put on the computer.",
        example: r#"from nixpkgs import glib.dev

package my-tool {
	files {
		/etc/nami-os/schemas {
			tools {
				glib.dev
			}
			script `
				mkdir -p "$out"
				for p in $packages; do cp "$p"/share/glib-2.0/schemas/*.xml "$out"/ 2>/dev/null || true; done
				glib-compile-schemas "$out"
				`
		}
	}
}"#,
    },
    Option_ {
        key: "authentication (package.nami)",
        kind: "program and login, password, su or its rules; all and lines for every login",
        summary: "The login rules (PAM). A program a package brings that checks who you are gets its rules: `login` (as logging in), `password` (the password alone), `su` (root goes ahead, anyone else gives their password), or the rules themselves. `all` are lines for every way to log in, each after nami's own of its kind; an `auth sufficient` one (a fingerprint) is tried before the password.",
        example: r#"package my-tool {
	authentication {
		sudo "su"
		all {
			"auth sufficient /run/current-system/sw/lib/security/pam_fprintd.so max-tries=1 timeout=10"
		}
	}
}"#,
    },
    Option_ {
        key: "setuid (package.nami)",
        kind: "paths in the packages",
        summary: "Programs that act as root for whoever runs them (sudo, passwd, mount), copied to /run/wrappers/bin with the setuid bit, as they must be.",
        example: r#"package my-tool {
	setuid {
		bin/sudo
	}
}"#,
    },
    Option_ {
        key: "groups (package.nami)",
        kind: "group and everyone or admins",
        summary: "Groups the people on the computer join, everyone or its admins (the group itself comes from the package's sysusers file).",
        example: r#"package my-tool {
	groups {
		scanner "everyone"
		lpadmin "admins"
	}
}"#,
    },
    Option_ {
        key: "name-lookup (package.nami)",
        kind: "NSS entries",
        summary: "Ways to look up computers' names before DNS, in /etc/nsswitch.conf's hosts line; their modules are found in the packages.",
        example: r#"package my-tool {
	name-lookup [
		"mdns_minimal [NOTFOUND=return]"
	]
}"#,
    },
    Option_ {
        key: "boot (package.nami)",
        kind: "{ kernel, microcode, initrd-programs, initrd-modules, kernel-options }",
        summary: "What starts before the computer's own disk is there: `kernel` (by its nixpkgs name: `linux_zen`, `linux_xanmod`; nixpkgs' default without; the packages built for a kernel, `linuxPackages.nvidia_x11`, are then that one's: kernel-zen lists it), `microcode` (archives the kernel reads first, from the packages the processor's updates), `initrd-programs` and `initrd-modules` (what the initrd needs: cryptsetup and dm_crypt, to unlock an encrypted disk), `kernel-options` (the kernel's command line, in every boot entry: a hardware fix like `pcie_aspm=off`; each package's are joined).",
        example: r#"package my-tool {
	boot {
		initrd-programs {
			bin/cryptsetup
		}
		initrd-modules {
			dm_crypt
			xts
		}
		kernel-options [
			pcie_aspm=off
		]
	}
}"#,
    },
    Option_ {
        key: "drivers (package.nami)",
        kind: "{ firmware, graphics, graphics-32bit, kernel-modules }, each names of packages",
        summary: "Drivers: `firmware` goes in /lib/firmware (`linux-firmware`, in base); `graphics` are the graphics drivers, whose libraries go together in /run/opengl-driver, where OpenGL, EGL, Vulkan and GBM look (`mesa`, in desktop); `graphics-32bit` are their 32-bit builds, in /run/opengl-driver-32, for 32-bit programs (`pkgsi686Linux.mesa`, in steam); `kernel-modules` are packages of modules built for the system's kernel (linuxPackages), which join its own in /lib/modules. packages/nvidia/package.nami has all three.",
        example: r#"package my-tool {
	drivers {
		firmware {
			linuxPackages.nvidia_x11.firmware
		}
		graphics {
			linuxPackages.nvidia_x11.out
		}
		kernel-modules {
			linuxPackages.nvidia_x11_stable_open
		}
	}
}"#,
    },
    Option_ {
        key: "libraries (package.nami)",
        kind: "names of packages",
        summary: "Libraries for programs built for other distributions (a downloaded tarball, an AppImage, a game, npm's and pip's prebuilt programs): they ask for their loader at /lib64/ld-linux-x86-64.so.2, which is nix-ld when a package lists it, and it finds their libraries in these packages' lib/ (a package's lib output too), and only for them: the system's own programs don't see them. Each package's are joined; other-linuxes and other-linuxes-desktop list a generous set. A person's own come with `nami libraries --add <program>`.",
        example: r#"from nixpkgs import nix-ld

package my-tool {
	packages {
		nix-ld
	}
	libraries {
		zlib
		openssl
		libx11
		gtk3
	}
}"#,
    },
    Option_ {
        key: "test (package.nami, a build)",
        kind: "`command` \"what it says\", or a name { command, expect }",
        summary: "What a package has to do once it's built: a command with the package's programs, and what it says, a regular expression that a line of it must match. They run after the build, in the same sandbox, with no network. A package that doesn't pass isn't kept, so it's never installed. (What to check on a computer is in a checks.nami.)",
        example: r#"package hello {
	version 2.12.1
	source https://ftp.gnu.org/gnu/hello/hello-2.12.1.tar.gz
	test "says hello" {
		command "hello"
		expect "^Hello, world!$"
	}
}"#,
    },
    Option_ {
        key: "checks.nami (next to a package.nami)",
        kind: "test \"name\" { command, expect }",
        summary: "How to tell a package works, on a computer nami made: a name, a command, and what its output has (a regular expression). It's a file of its own next to the package.nami.",
        example: r#"test "printing runs" {
	command "lpstat -r"
	expect "scheduler is running"
}"#,
    },
    Option_ {
        key: "exclude",
        kind: "names of packages or services",
        summary: "Packages the packages you list bring that you don't want on the computer. The name of one of nami's (`printing`, `plymouth`) leaves it out wherever it's listed, with all it sets up. A service named whole (`systemd-networkd.service`) is kept off on a computer nami made (masked): the computer's, or each person's (`gcr-ssh-agent.socket`).",
        example: r#"from ../packages import namios
from nami import printing
from nixpkgs import gnome-calculator

system {
	packages {
		namios
	}
	exclude {
		printing
		gnome-calculator
	}
}"#,
    },
    Option_ {
        key: "secure-boot (package.nami)",
        kind: "shim or mokmanager { from, sha256, file }",
        summary: "Where the computer's Secure Boot start comes from: shim (signed by Microsoft) and its MokManager, a file each in a Debian package (`from`: its addresses, the first that answers; its `sha256`; the `file` in it). nami's own is packages/secure-boot/package.nami, which base lists; shim starts systemd-boot and kernels signed with the computer's own key.",
        example: r#"package my-tool {
	secure-boot {
		shim {
			from "https://deb.debian.org/debian/pool/main/s/shim-signed/shim-signed_1.51+16.1-2_amd64.deb"
			sha256 "..."
			file "usr/lib/shim/shimx64.efi.signed"
		}
		mokmanager {
			from "https://deb.debian.org/debian/pool/main/s/shim-helpers-amd64-signed/shim-helpers-amd64-signed_1+16.1+2_amd64.deb"
			sha256 "..."
			file "usr/lib/shim/mmx64.efi.signed"
		}
	}
}"#,
    },
    Option_ {
        key: "hardware (package.nami)",
        kind: "{ pci, usb }, each vendor:device (hex), or vendor:* for any of the vendor's",
        summary: "What hardware the package is for, by the ids `lspci -nn` and `lsusb` show. `nami doctor` says which packages (nami's examples and your packages/ folder's) a computer's devices are for and how to add one it doesn't list; `nami check` of the computer's own file notes a listed one it has nothing for (fine when the file is for other computers too). It changes nothing that's installed: nvidia's drivers load only with an NVIDIA card either way.",
        example: r#"package my-tool {
	hardware {
		pci {
			10de:1b80
			10de:1b81
		}
		usb {
			046d:*
		}
	}
}"#,
    },
    Option_ {
        key: "source (package.nami: a build)",
        kind: "an address, a path, or { url, sha256 }; or one for each kind of computer: { x86_64-linux { url, sha256 } aarch64-linux { url, sha256 } }",
        summary: "What a package file builds from: a tarball or zip at an address, or a folder (from the package file's). An address's sha256 needn't be written: the first build records it in the nami.lock next to package.nami, and after that a file that isn't the same is refused, with what changed (`nami package update --refetch` takes the new one). `nami package from-url` and `nami package new` write the package file for you. A program that comes ready-made has a download for each kind of computer: put each under its kind (`x86_64-linux`, `aarch64-linux`), and each computer builds from its own.",
        example: r#"package my-tool {
	source https://github.com/BurntSushi/ripgrep/archive/refs/tags/14.1.1.tar.gz
}"#,
    },
    Option_ {
        key: "build-system (package.nami: a build)",
        kind: "cargo | go | python | node | meson | cmake | autotools | make",
        summary: "How a package file's program is built, when its source's files shouldn't decide. Without it nami works it out: Cargo.toml is cargo (its crates as Cargo.lock pins them), go.mod go (its modules as go.sum pins them), meson.build meson, CMakeLists.txt cmake, configure (or configure.ac) autotools, pyproject.toml or setup.py python (deps are the catalog's Python packages), package.json node (npm, its packages as package-lock.json pins them), a Makefile make. Dependencies are fetched before the build, which never has the network. A package file with build steps of its own (`build`, `install`) is built as they say. `cargo-flags` and `go-flags` are added to `cargo build` and `go install`.",
        example: r#"package my-tool {
	source https://github.com/BurntSushi/ripgrep/archive/refs/tags/14.1.1.tar.gz
	build-system cargo
	cargo-flags [
		"--features"
		pcre2
	]
}"#,
    },
];

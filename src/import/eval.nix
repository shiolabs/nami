# What a NixOS or home-manager configuration sets, as Nix evaluates it:
# every option some file in the flake defines (not nixpkgs' or
# home-manager's own modules), with its value, in the shape the
# configuration is written in. `nami import` reads this like a file, so it
# works however the flake is put together (flake-parts, helper functions,
# hosts directories...).
#
# Values are data: a package is { __pkg = { name, pname, ... }; }, a path
# { __path = "..."; }, a function or what fails to evaluate
# { __unknown = "..."; } or { __failed = true; } (see `cause`).
# flake: the flake itself (call.nix), or a locked reference to one. want: "user" (a home
# configuration, else a computer's home-manager user and user units) or "system" (a NixOS or
# nix-darwin configuration). name: which configuration; else the one named after user or host.
{ flake, want, system, name ? "", user ? "", host ? "", refer ? false }:
let
  f = if builtins.isString flake then builtins.getFlake flake else flake;
  # nixpkgs' lib: the configuration's own (a NixOS one has it, a home one
  # through its pkgs), else whichever input has it (not every flake calls
  # its nixpkgs `nixpkgs`).
  inputLib = builtins.foldl' (a: i: if a == null && (i ? lib) && (i.lib ? evalModules) then i.lib else a) null (builtins.attrValues (f.inputs or { }));
  lib = cfg.lib or cfg.pkgs.lib or (if inputLib != null then inputLib else f.inputs.nixpkgs.lib);
  src = toString (f.sourceInfo or f).outPath;
  # An option's definitions, each with its file; a nixpkgs from before 2023 has them in two lists.
  defsOf = o: o.definitionsWithLocations or (lib.zipListsWith (file: value: { inherit file value; }) (o.files or [ ]) (o.definitions or [ ]));
  # Definitions from the flake's own files; the generated hardware file is
  # this machine's disks and drivers, which the distro has its own of. A
  # module written where the configuration is made has no file to name.
  mine = d: (lib.hasPrefix src (toString d.file) && baseNameOf (toString d.file) != "hardware-configuration.nix") || toString d.file == "<unknown-file>";

  # home-manager's own command looks in the two others too.
  sets = {
    nixos = f.nixosConfigurations or { };
    darwin = f.darwinConfigurations or { };
    home = f.homeConfigurations or f.legacyPackages.${system}.homeConfigurations or f.packages.${system}.homeConfigurations or { };
  };
  onMac = builtins.match ".*-darwin" system != null;
  computers = if onMac then [ "darwin" "nixos" ] else [ "nixos" "darwin" ];
  order = if want == "user" then [ "home" ] ++ computers else computers ++ [ "home" ];
  # `name` in a set: itself, or a person at that computer (`ada@laptop`).
  starts = p: n: builtins.substring 0 (builtins.stringLength p) n == p;
  ends = e: n: let l = builtins.stringLength n - builtins.stringLength e; in l >= 0 && builtins.substring l (-1) n == e;
  named = k: n:
    let
      all = builtins.attrNames sets.${k};
      at = builtins.filter (ends "@${n}") all;
      ours = builtins.filter (starts "${user}@") at;
    in
    if builtins.elem n all then n
    else if k != "home" || at == [ ] then null
    else if ours != [ ] then builtins.head ours
    else builtins.head at;
  first = p: l: let r = builtins.filter p l; in if r == [ ] then null else builtins.head r;
  kind =
    let
      byName = first (k: named k name != null) order;
      byHost = if want == "user" && sets.home != { } then null else first (k: builtins.hasAttr host sets.${k}) computers;
      any = first (k: sets.${k} != { }) order;
    in
    if name != "" then (if byName != null then byName else "missing")
    else if byHost != null then byHost
    else if any != null then any
    else "none";
  configs = sets.${kind} or { };
  # What to choose from, when nothing says which.
  names = if kind == "missing" then builtins.concatMap (k: builtins.attrNames sets.${k}) order
    else if kind == "home" then builtins.attrNames configs
    else builtins.concatMap (k: builtins.attrNames sets.${k}) computers;
  # (builtins only: lib comes from the configuration picked here.)
  userAt = first (starts "${user}@") names;
  picked =
    if name != "" then named kind name
    else if kind == "home" && builtins.elem user names then user
    else if kind == "home" && named "home" host != null && (userAt == null || starts "${user}@" (named "home" host)) then named "home" host
    else if kind == "home" && userAt != null then userAt
    else if builtins.hasAttr host configs then host
    else builtins.head (builtins.attrNames configs);
  cfg = configs.${picked};

  try = v: let r = builtins.tryEval v; in if r.success then r.value else { __failed = true; };

  # Whether a value is there at all; one that fails is, to say so.
  given = v: let r = builtins.tryEval (plain v != null); in !r.success || r.value;

  # mkIf, mkMerge, mkDefault/mkForce, mkBefore/mkAfter inside a value, as
  # what they mean here.
  plain = v:
    if builtins.isAttrs v && v ? _type then
      if v._type == "if" then (if v.condition then plain v.content else null)
      else if v._type == "merge" then merge (map plain v.contents)
      else if v._type == "override" || v._type == "order" then plain v.content
      else v
    else v;

  # Several definitions of one option, as the module system merges them for
  # the common types: lists add up, sets merge (later wins), else the last.
  merge = vals:
    let vs = builtins.filter (x: x != null) vals; in
    if vs == [ ] then null
    else if builtins.all builtins.isList vs then lib.concatLists vs
    else if builtins.all (x: builtins.isAttrs x && !lib.isDerivation x) vs then
      builtins.foldl' (a: b: a // lib.mapAttrs (k: bv: if a ? ${k} then merge [ a.${k} bv ] else bv) b) { } vs
    else lib.last vs;

  # nixpkgs without the flake's overlays, to tell a package they change.
  pristine = import cfg.pkgs.path { inherit (cfg.pkgs.stdenv.hostPlatform) system; overlays = [ ]; config = { allowUnfree = true; allowBroken = true; }; };

  # A package by its name, and what's the flake's own in it: its file in the flake (`at`), its text
  # if it's a script, and what's changed from nixpkgs' at the same version (`patches` added, or
  # `changed`, the names of the rest).
  package = v:
    let
      str = toString;
      at = v.meta.position or "";
      a = v.drvAttrs or { };
      file = a.destination or "";
      base = pristine.${v.pname or ""};
      # (Without the hashes: the same step can name a package built with other settings.)
      bare = s: builtins.concatStringsSep "" (builtins.filter builtins.isString (builtins.split "/nix/store/[0-9a-z]{32}-" (builtins.unsafeDiscardStringContext s)));
      show = x: if builtins.isList x then map (y: if lib.isDerivation y then y.name else bare (str y)) x else if x == null then null else bare (str x);
      differs = k: show (a.${k} or null) != show (base.drvAttrs.${k} or null);
      ours = a.patches or [ ];
      theirs = base.drvAttrs.patches or [ ];
      more = lib.drop (builtins.length theirs) ours;
      added = map show ours != [ ] && builtins.length ours > builtins.length theirs && show (lib.take (builtins.length theirs) ours) == show theirs;
      changed = builtins.filter differs [
        "configureFlags" "cmakeFlags" "mesonFlags" "makeFlags" "cargoBuildFeatures" "cargoBuildFlags" "tags" "ldflags"
        "prePatch" "postPatch" "preConfigure" "configurePhase" "postConfigure" "preBuild" "buildPhase" "postBuild" "preInstall" "installPhase" "postInstall" "preFixup" "postFixup"
      ] ++ lib.optional (differs "patches" && !added) "patches";
      same = builtins.tryEval (v ? pname && v ? version && pristine ? ${v.pname} && lib.isDerivation base && base.version or "" == v.version);
      from = builtins.tryEval (if same.success && same.value then (let x = { inherit changed; patches = if added then map str more else [ ]; }; in builtins.deepSeq x x) else { });
    in
    { name = try (v.name or ""); pname = try (v.pname or ""); }
    // (let r = builtins.tryEval (lib.hasPrefix src at); in if r.success && r.value then { at = str at; } else { })
    // (let r = builtins.tryEval (builtins.isString (a.text or null) && lib.hasPrefix "/bin/" file); in if r.success && r.value then { script = lib.removePrefix "/bin/" file; text = str a.text; } else { })
    // (if from.success then lib.filterAttrs (_: x: x != [ ]) from.value else { });

  data = depth: v0:
    let v = plain v0; t = builtins.typeOf v; in
    if depth > 14 then { __unknown = "nested too deeply"; }
    else if t == "set" && v ? stdenv && v ? callPackage then { __unknown = "a whole package set"; }
    else if lib.isDerivation v then { __pkg = package v; }
    else if t == "set" && v._type or null == "gvariant" then { __gvariant = toString v; }
    # What turns itself into text (a path of an input, a colour), as Nix would.
    else if t == "set" && (v ? __toString || v ? outPath) then toString v
    else if t == "set" then lib.mapAttrs (_: x: try (data (depth + 1) x)) (lib.filterAttrs (k: x: k != "_module" && given x) v)
    else if t == "list" then map (x: try (data (depth + 1) x)) (builtins.filter given v)
    else if t == "lambda" then { __unknown = "a function"; }
    else if t == "path" then { __path = toString v; }
    else v;

  # One option, as the flake's own files define it (not the final value,
  # which has every default of a submodule in it too).
  value = o:
    let defs = builtins.filter mine (defsOf o); in
    if defs == [ ] then null
    else data 0 (merge (map (d: plain d.value) defs));

  # The parts of a configuration nami has a place for (or lists): the rest
  # (hardware, initrd, ...) is never forced, since an option nothing uses
  # may not even evaluate (hardware.nvidia.* without an NVIDIA card), and
  # that's an error tryEval can't catch.
  roots = {
    nixos = [ "programs" "services" "environment" "users" "systemd" "boot" "i18n" "time" "networking" "console" "fonts" "nixpkgs" "xdg" "security" "virtualisation" ];
    darwin = [ "programs" "services" "environment" "users" "launchd" "homebrew" "system" "security" "networking" "time" "fonts" "nixpkgs" ];
    home = [ "home" "programs" "services" "xdg" "gtk" "qt" "dconf" "systemd" "launchd" "fonts" "nixpkgs" "editorconfig" ];
  };
  bootKeys = [ "kernel" "kernelModules" "blacklistedKernelModules" "extraModprobeConfig" "loader" ];

  # Renamed and removed options are invisible shims whose value aborts
  # (uncatchable too): their value is never touched, but what the flake
  # wrote in them is read, under the old name (`programs.git.userName`),
  # which the mappings know; the new option only has the shim's copy, in
  # home-manager's file.
  shim = o: (o.visible or true) == false;

  # Something switched off (`enable` false, by anyone) isn't entered either,
  # nor what's only left as a renamed shim.
  off = opts: opts ? enable && lib.isOption opts.enable
    && (shim opts.enable || (let r = builtins.tryEval (opts.enable.value == false); in r.success && r.value));

  walk = depth: opts:
    if depth > 12 then { }
    else
      lib.filterAttrs (_: x: x != null) (lib.mapAttrs
        (n: o:
          let
            r = builtins.tryEval (
              if lib.isOption o then value o
              else if builtins.isAttrs o && !lib.isDerivation o && n != "_module" && !(depth > 0 && off o) then
                (let w = walk (depth + 1) (if depth == 0 && n == "boot" then lib.getAttrs (builtins.filter (k: o ? ${k}) bootKeys) o else o); in if w == { } then null else w)
              else null);
          in
          # (nixpkgs has values of its own that fail: a package someone has to choose.)
          if r.success then r.value else if lib.isOption o && (let d = builtins.tryEval (builtins.any mine (defsOf o)); in d.success && d.value) then { __failed = true; } else null)
        opts);

  # home-manager inside NixOS or nix-darwin: the user's own evaluation. A nixpkgs from before
  # options kept it (valueMeta) has it made again from the same modules.
  hmOption = cfg.options.home-manager.users;
  hmUsers =
    if kind == "home" || !(cfg.options ? home-manager.users) then { }
    else if hmOption ? valueMeta.attrs then lib.mapAttrs (_: u: u.configuration) hmOption.valueMeta.attrs
    else
      let
        type = hmOption.type.nestedTypes.elemType.functor.payload;
        defs = builtins.filter (d: builtins.isAttrs d.value) (defsOf hmOption);
        of = u: lib.evalModules {
          inherit (type) specialArgs;
          modules = type.modules ++ [{ _module.args.name = u; }]
            ++ map (d: { _file = d.file; } // (if d.value.${u} ? _type then { config = d.value.${u}; } else { imports = [ d.value.${u} ]; })) (builtins.filter (d: d.value ? ${u}) defs);
        };
      in
      lib.genAttrs (lib.unique (builtins.concatMap (d: builtins.attrNames d.value) defs)) of;
  hmUser =
    if hmUsers == { } then ""
    else if builtins.hasAttr user hmUsers then user
    else if builtins.length (builtins.attrNames hmUsers) == 1 then builtins.head (builtins.attrNames hmUsers)
    else "";

  # One place of a configuration at a time, for a session that goes on after an error: `get` is
  # what's set at `path`, null for nothing, and `under` the names below it, to read those one by
  # one when the whole doesn't evaluate.
  tree = which: if which == "home" && kind != "home" then hmUsers.${hmUser}.options else cfg.options;
  descend = builtins.foldl' (o: k: o.${k});
  prefixes = path: builtins.genList (i: lib.take (i + 1) path) (builtins.length path);
  shut = which: path: builtins.any (p: builtins.length p > 1 && (let o = descend (tree which) p; in !lib.isOption o && off o)) (prefixes path);
  keys = path: o: builtins.filter (k: k != "_module" && (path != [ "boot" ] || builtins.elem k bootKeys)) (builtins.attrNames o);
  value' = which: path:
    if shut which path then null
    else
      let o = descend (tree which) path; in
      if lib.isOption o then value o
      else if !builtins.isAttrs o || lib.isDerivation o then null
      else let w = walk (builtins.length path) (lib.getAttrs (keys path o) o); in if w == { } then null else w;
  # As text, with the derivations it refers to: what a file only Nix has says is read from those.
  get = which: path:
    let json = builtins.toJSON (value' which path); in
    if refer then json else { json = builtins.unsafeDiscardStringContext json; drvs = drvs json; };
  # Fails as the value at `path` does, for its error: one `data` caught has only that it did.
  cause = which: path:
    let
      option = o: p:
        if lib.isOption o then inside (merge (map (d: plain d.value) (builtins.filter mine (defsOf o)))) p
        else if p == [ ] then null else option o.${builtins.head p} (builtins.tail p);
      inside = v: p: if p == [ ] then builtins.seq (plain v) null else inside (plain v).${builtins.head p} (builtins.tail p);
    in
    option (tree which) path;
  under = which: path:
    let o = descend (tree which) path; in
    if shut which path || lib.isOption o || !builtins.isAttrs o || lib.isDerivation o then [ ] else keys path o;
  hasRoots = which: builtins.filter (k: (tree which) ? ${k}) roots.${if which == "home" then "home" else kind};

  # The files home-manager links into ~, one at a time: its text when it has one, else its source
  # and the derivations that make it, so nami reads what it can without building all they refer to.
  home = if kind == "home" then cfg else if hmUser != "" then hmUsers.${hmUser} else null;
  homeFile = home.config.home.file;
  homeDir = if home == null then "" else home.config.home.homeDirectory;
  files = if home == null then [ ] else builtins.attrNames homeFile;
  drvs = s: builtins.filter (lib.hasSuffix ".drv") (builtins.attrNames (builtins.getContext s));
  file = n:
    let
      x = homeFile.${n};
      t = x.target;
      at = home.config.home.homeDirectory + "/";
      from = toString x.source;
      text = if x.text or null != null then x.text else null;
    in
    if !(x.enable or true) then null
    else if refer then (if text == null then from else text)
    else {
      target = if lib.hasPrefix at t then lib.removePrefix at t else t;
      source = builtins.unsafeDiscardStringContext from;
      text = if text == null then null else builtins.unsafeDiscardStringContext text;
      executable = x.executable or null;
      # What the source is made by, and what its text refers to.
      drvs = if text == null then drvs from else [ ];
      refs = if text == null then [ ] else drvs text;
    };

  # The files and units of home-manager's module for the options at `path` (`programs.bat`): what
  # its settings come to, whatever they're called.
  owned = path:
    let
      top = lib.attrByPath path { } home.options;
      options = o: if lib.isOption o then [ o ] else if builtins.isAttrs o then builtins.concatMap (x: if lib.isOption x then [ x ] else [ ]) (builtins.attrValues o) else [ ];
      from = lib.unique (builtins.concatMap (o: map toString (o.declarations or [ ])) (options top));
      own = path: let o = lib.attrByPath path null home.options; in
        if o == null then [ ] else builtins.concatMap (d: let v = plain d.value; in if builtins.isAttrs v then builtins.attrNames v else [ ]) (builtins.filter (d: builtins.elem (toString d.file) from) (defsOf o));
    in
    map (n: { root = ""; name = n; }) (own [ "home" "file" ])
    ++ map (n: { root = ".config/"; name = n; }) (own [ "xdg" "configFile" ])
    ++ map (n: { root = ".local/share/"; name = n; }) (own [ "xdg" "dataFile" ])
    ++ map (n: { root = ".config/systemd/user/"; name = "${n}.service"; }) (own [ "systemd" "user" "services" ]);

  # What the NixOS module of an enabled service makes of its settings, for the parts nami can have
  # as they are: the units, the accounts they run as, their folders and files in /etc. `also`: what
  # else it sets up. The module's file is where its `enable` is declared.
  module = name:
    let
      service = cfg.options.services.${name};
      from = lib.unique (builtins.concatMap (o: map toString (o.declarations or [ ])) (builtins.filter lib.isOption (builtins.attrValues service)));
      # A package or a path as the text it is in a unit.
      text = v: if builtins.isList v then map text v else if builtins.isPath v || (builtins.isAttrs v && v ? outPath) then toString v else v;
      own = path: let o = lib.attrByPath path null cfg.options; in
        if o == null then [ ] else builtins.filter (d: builtins.elem (toString d.file) from) (defsOf o);
      defined = path: lib.unique (builtins.concatMap (d: let v = plain d.value; in if builtins.isAttrs v then builtins.attrNames (lib.filterAttrs (_: given) v) else [ ]) (own path));
      filled = lib.filterAttrs (_: v: v != null && v != [ ] && v != { } && v != "");
      units = lib.genAttrs (defined [ "systemd" "services" ]) (n:
        let u = cfg.config.systemd.services.${n}; in
        filled {
          # (unitConfig and serviceConfig have what the shorter options say.)
          inherit (u) enable wantedBy requiredBy startAt path;
          environment = lib.mapAttrs (_: toString) (filled (removeAttrs u.environment [ "PATH" "LOCALE_ARCHIVE" "TZDIR" ]));
          unitConfig = lib.mapAttrs (_: text) (filled u.unitConfig);
          serviceConfig = lib.mapAttrs (_: text) (filled u.serviceConfig);
        });
      timers = lib.genAttrs (defined [ "systemd" "timers" ]) (n: let t = cfg.config.systemd.timers.${n}; in filled { inherit (t) enable wantedBy timerConfig; });
      sockets = lib.genAttrs (defined [ "systemd" "sockets" ]) (n:
        let t = cfg.config.systemd.sockets.${n}; in
        filled { inherit (t) enable wantedBy listenStreams listenDatagrams; socketConfig = lib.mapAttrs (_: text) (filled t.socketConfig); });
      etc = lib.genAttrs (defined [ "environment" "etc" ]) (n:
        let e = cfg.config.environment.etc.${n}; in { inherit (e) enable target mode user group; source = toString e.source; });
      whole = {
        inherit units timers sockets etc;
        sysctl = merge (map (d: plain d.value) (own [ "boot" "kernel" "sysctl" ]));
        udevRules = map (d: plain d.value) (own [ "services" "udev" "extraRules" ]);
        polkitRules = map (d: plain d.value) (own [ "security" "polkit" "extraConfig" ]);
        kernelModules = lib.concatLists (map (d: plain d.value) (own [ "boot" "kernelModules" ]));
        users = lib.genAttrs (defined [ "users" "users" ]) (n: let u = cfg.config.users.users.${n}; in filled { inherit (u) isSystemUser uid group home description extraGroups; });
        groups = lib.genAttrs (defined [ "users" "groups" ]) (n: filled { inherit (cfg.config.users.groups.${n}) gid members; });
        tmpfiles = {
          rules = builtins.concatMap (d: plain d.value) (own [ "systemd" "tmpfiles" "rules" ]);
          settings = merge (map (d: plain d.value) (own [ "systemd" "tmpfiles" "settings" ]));
        };
      };
    in
    if service ? enable && lib.isOption service.enable && !service.enable.value then { off = true; } else {
      made = data 0 whole;
      drvs = (if refer then s: s else drvs) (builtins.toJSON { inherit units sockets etc; inherit (whole) udevRules polkitRules; });
      also = builtins.filter (p: own (lib.splitString "." p) != [ ]) [
        "systemd.paths" "systemd.targets" "systemd.packages" "security.wrappers" "security.pam.services"
        "services.dbus.packages" "services.udev.packages" "networking.nftables.tables" "system.activationScripts"
        "services.phpfpm.pools" "services.nginx.virtualHosts" "services.httpd.enable" "services.caddy.virtualHosts" "services.postgresql.enable" "services.mysql.enable" "services.redis.servers" "services.cron.systemCronJobs"
      ];
    };

  # sops-nix's and agenix's secrets: which file each is in, and where it's put. Never what they say.
  secrets = which:
    let
      opts = tree which;
      c = if which == "home" then home.config else cfg.config;
      of = kind: file: x: map
        (n: data 0 (lib.filterAttrs (_: v: given v) { inherit kind; name = n; path = x.${n}.path or null; from = toString (x.${n}.${file} or ""); key = x.${n}.key or null; owner = x.${n}.owner or null; mode = x.${n}.mode or null; }))
        (builtins.attrNames x);
    in
    (if opts ? sops.secrets then of "sops" "sopsFile" c.sops.secrets else [ ])
    ++ (if opts ? age.secrets then of "age" "file" c.age.secrets else [ ]);
in
{
  inherit get under cause hasRoots homeDir files file module owned secrets;
  # Before anything of the configuration itself is read: a flake can be for a dev shell alone.
  which = { inherit kind names; };
  # Whether its modules go together at all.
  whole = builtins.isAttrs cfg.options;
  about = {
    inherit kind src names;
    name = picked;
    homeUser = hmUser;
    homeUsers = builtins.attrNames hmUsers;
  };
}

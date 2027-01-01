{
  description = "nami's test flake";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11";
  nixConfig.extra-substituters = [ "https://cache.example.invalid" ];
  outputs = { self, nixpkgs }: let
    pkgs = nixpkgs.legacyPackages.x86_64-linux;
  in {
    packages.x86_64-linux = {
      greet = pkgs.writeShellScriptBin "greet" ''echo "hello from ${self.lastModifiedDate or "a flake"}"'';
      # Built before it, since the flake reads them (import from derivation): text, a program
      # by a link into another package, and Nix code made from a file of the flake's own.
      builds-to-read = pkgs.writeShellScriptBin "builds-to-read" (builtins.readFile (pkgs.runCommand "made" { } "echo echo made > $out"));
      builds-more = let
        words = pkgs.runCommand "words" { } "mkdir $out; echo word > $out/a; test ! -e /etc/nami-test-secret || cat /etc/nami-test-secret > $out/a";
        linked = pkgs.runCommand "linked" { } "mkdir $out; ln -s ${words}/a $out/b";
        code = import (pkgs.runCommand "code.nix" { } "echo \"{ of = ''from $(wc -l < ${./lines})''; }\" > $out");
      in pkgs.writeShellScriptBin "builds-more" "echo ${pkgs.lib.trim (builtins.readFile "${linked}/b")} '${code.of}'";
      builds-badly = pkgs.writeShellScriptBin "builds-badly" (builtins.readFile (pkgs.runCommand "broken" { } "echo it is broken; exit 3"));
      # A Git repository with a submodule.
      submodules = pkgs.writeShellScriptBin "submodules" "ls ${builtins.fetchGit { url = "https://github.com/githubtraining/example-dependency"; rev = "1fcbf0f1a49be44f3f4ca9bf16cd1cc0fe1e6d1a"; submodules = true; }}/js";
      # Refused: what it reaches isn't a flake's to reach.
      reads-root = pkgs.writeShellScriptBin "reads-root" ''echo "${builtins.readFile "/etc/nami-test-secret"}"'';
    };
  };
}

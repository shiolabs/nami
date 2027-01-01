{
  description = "nami's test flake";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11";
  nixConfig.extra-substituters = [ "https://cache.example.invalid" ];
  outputs = { self, nixpkgs }: let
    pkgs = nixpkgs.legacyPackages.x86_64-linux;
  in {
    packages.x86_64-linux = {
      greet = pkgs.writeShellScriptBin "greet" ''echo "hello from ${self.lastModifiedDate or "a flake"}"'';
      # Refused: what these reach isn't a flake's to reach.
      reads-root = pkgs.writeShellScriptBin "reads-root" ''echo "${builtins.readFile "/etc/nami-test-secret"}"'';
      builds-to-read = pkgs.writeShellScriptBin "builds-to-read" (builtins.readFile (pkgs.runCommand "made" { } "echo echo made > $out"));
    };
  };
}

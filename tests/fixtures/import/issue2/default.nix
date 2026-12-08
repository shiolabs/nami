{
  pkgs,
  lib,
  config,
  ...
}:
{
  home.packages = with pkgs; [
    air
    delve
    gofumpt
    golangci-lint
    golangci-lint-langserver
    gopls
  ];

  programs = {
    claude-code = {
      lspServers.go = {
        args = [ "serve" ];
        command = lib.getExe pkgs.gopls;
        extensionToLanguage.".go" = "go";
      };

      plugins.cc-skills-golang = pkgs.fetchFromGitHub {
        owner = "samber";
        repo = "cc-skills-golang";
        rev = "466ea6dfd4aecb5c19caf29e7595e752c66c1a5d";
        hash = "sha256-+NLRtVyE8XbpVGhIrKqT1cB+9+lejlMat30iRX1m0YE=";
      };

      rules.go = ''
        ---
        paths: ["**/*.go", "**/go.mod"]
        ---
        - Use `gofumpt` for formatting and `golangci-lint run` for linting.
        - Use `dlv` for debugging and `air` for hot reload with `.air.toml`.
        - GOPATH is `~/Developer/.go`.
      '';
    };

    go = {
      enable = true;
      env.GOPATH = "${config.home.homeDirectory}/Developer/.go";
      telemetry.mode = "off";
    };

    helix.languages.language-server.gopls.config.gofumpt = true;

    zed-editor = {
      extensions = [ "golangci-lint" ];

      userSettings = {
        languages.Go.language_servers = [
          "gopls"
          "golangci-lint"
        ];

        lsp = {
          gopls = {
            binary.path = lib.getExe pkgs.gopls;
            initialization_options.gofumpt = true;
          };

          golangci-lint.initialization_options.command = [
            "golangci-lint"
            "run"
            "--output.json.path"
            "stdout"
            "--show-stats=false"
            "--output.text.path="
          ];
        };
      };
    };
  };
}

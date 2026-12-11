{ pkgs, ... }:
{
  home.stateVersion = "24.11";

  programs = {
    zed-editor = {
      enable = true;
      userSettings.vim_mode = true;
      userKeymaps = [
        {
          context = "Workspace";
          bindings."ctrl-shift-t" = "workspace::NewTerminal";
        }
      ];
    };

    helix = {
      enable = true;
      settings = {
        theme = "onedark";
        editor.line-number = "relative";
      };
      languages.language-server.gopls.config.gofumpt = true;
    };

    git = {
      enable = true;
      userName = "Ada Lovelace";
      userEmail = "ada@example.org";
      extraConfig.init.defaultBranch = "main";
      ignores = [ ".direnv" ];
    };

    claude-code = {
      enable = true;
      settings.includeCoAuthoredBy = false;
      memory.source = ./CLAUDE.md;
      rules = {
        go = ''
          - Use gofumpt.
        '';
        review = ./review.md;
      };
    };
  };
}

# The outputs of a flake that can't be fetched, as the files that take from it use them: a module or
# overlay does nothing; any other value fails, and only what uses it with it.
{ name, used, names, lenient }:
let
  has = re: builtins.any (s: builtins.match ".*(${re}).*" s != null);
  leaf = path:
    if lenient || has "[mM]odule|[pP]rofile" path then { }
    else if has "[oO]verlay" path then (_: _: { })
    else throw "it needs the input ${name}, which couldn't be fetched";
  tree = path: uses:
    let
      deeper = builtins.filter (u: u != [ ]) uses;
      heads = map builtins.head deeper;
      sub = k: tree (path ++ [ k ]) (map builtins.tail (builtins.filter (u: builtins.head u == k) deeper));
      all = builtins.concatMap (k: if k == "*" then [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ] ++ names else [ k ]) heads;
    in
    if deeper == [ ] then leaf path
    else builtins.listToAttrs (map (k: { name = k; value = if builtins.elem k heads then sub k else sub "*"; }) all);
in
if used == [ ] then { } else tree [ ] used

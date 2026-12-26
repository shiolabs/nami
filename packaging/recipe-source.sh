#!/bin/sh
# Writes a release's address and checksum for one kind of computer into a package file
# (package.nami, in nami's language), under its `source { }`: added when it has none for that
# kind yet. The other kinds' stay as they are. packaging/gui-source.sh and desktop-release.sh
# run it.
# usage: packaging/recipe-source.sh <package.nami> <x86_64-linux|aarch64-linux> <url> <sha256> [version]
set -eu
recipe=$1 system=$2 url=$3 sum=$4 version=${5:-}
awk -v sys="$system" -v url="$url" -v sum="$sum" -v ver="$version" '
  function add() { print "\t\t" sys " {"; print "\t\t\turl \"" url "\""; print "\t\t\tsha256 \"" sum "\""; print "\t\t}"; done = 1 }
  ver != "" && /^\tversion / { print "\tversion " ver; next }
  /^\tsource \{$/ { src = 1; print; next }
  # (The end of source: this kind of computer goes last, when it had none.)
  src && /^\t\}$/ { if (!done) add(); src = 0; mine = 0; ended = 1 }
  # (One source for every computer, not one under each kind: left as it is, and refused.)
  src && /^\t\t(url|sha256|path|name|type) / { one = 1 }
  src && $0 == "\t\t" sys " {" { mine = 1; found = 1; done = 1; print; next }
  src && /^\t\t\}$/ { mine = 0 }
  mine && /^\t\t\turl / { print "\t\t\turl \"" url "\""; n++; next }
  mine && /^\t\t\tsha256 / { print "\t\t\tsha256 \"" sum "\""; n++; next }
  { print }
  END { if (one || !ended || !done || (found && n != 2)) exit 1 }
' "$recipe" > "$recipe.new" || { rm -f "$recipe.new"; echo "$recipe: its source isn't by kind of computer (x86_64-linux { }, aarch64-linux { })"; exit 1; }
mv "$recipe.new" "$recipe"

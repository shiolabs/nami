---
title: "Your editor"
description: "Write a nami file in any editor, and find its mistakes with nami check."
---

A nami file is plain text, indented with tabs, so any editor opens it. Editors have no support for nami's language yet, apart from the one in Settings on namiOS.

## Check a file

`nami check` names each mistake by its line, and `nami apply` runs it first.

```sh
nami check system.nami
```

It knows every key and what it takes, the catalog's packages and your secrets.

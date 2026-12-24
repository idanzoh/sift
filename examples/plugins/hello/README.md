# Hello — a minimal Sift provider plugin

This is the smallest working Sift provider plugin. It answers `hello` and `hello <name>` with
one result that has an inline preview and two actions (a host-executed `copyText` action and a
plugin-owned `Custom` action). It is the canonical template for building your own provider.

## Build

```powershell
cd examples\plugins\hello
cargo build --release
```

The binary is written to `examples\plugins\hello\target\release\sift-plugin-hello.exe`.

## Install

Copy the executable and the manifest into a folder named after the plugin id under Sift's
plugins directory:

```powershell
$dir = "$env:APPDATA\Sift\plugins\hello"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item target\release\sift-plugin-hello.exe $dir\
Copy-Item plugin.json $dir\
```

Then open Sift Settings → Plugins → **Reload** (or restart Sift). Search for `hello` or
`hello Sift`, press Enter on the result (or use the *Greet again* action) to see the full
query → preview → action loop.

For development, set `SIFT_PLUGINS_DIR` to a folder that contains this plugin so you don't
have to copy files into `%APPDATA%`.

See `docs/plugin-development.md` for the full developer guide and protocol reference.

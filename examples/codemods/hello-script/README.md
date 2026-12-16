# Hello Script

Use a version of NVForever and `fnvtool` that includes the bundled script host.
No Rust installation is needed to edit, install, or package this example.

```text
fnvtool codemod check examples/codemods/hello-script
fnvtool codemod package examples/codemods/hello-script
```

Install the ZIP with Mod Organizer 2, or copy this folder into the NVForever
home directory's `codemods` folder. Enable **Hello Script** and accept its
permissions. The run log contains `codemod[hello-script]: Hello from Lua` when
a game loads. In the console, run `HelloScript_Add 2 3` to get `5`. The mod
stores the number of calls in each save.

See the [Script Host guide](../../../docs/codemods/script-host.md).

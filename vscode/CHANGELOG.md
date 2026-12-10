# Changes

The extension is released with the `pcbcraft` program and carries its version: what the program learned in each
release is in [the releases](https://github.com/hardcraft-ai/pcbcraft/releases). Here is what changed in the
extension itself.

## 0.1.0

The first version in the VS Code Marketplace and in Open VSX. Until now the extension was a file in each release.

- The `pcbcraft` program is offered from the project's releases when it is not on the machine, and an update when
  it is older than the extension was made with. **PCBCraft: Install or update the pcbcraft program** does the same
  when asked.
- The program's folder is added to the PATH of VS Code's terminals when it is not there, so that an AI in the
  terminal finds it.
- The program is made for Macs with an Intel processor too.
- The extension stays off in folders that are not trusted (Restricted Mode).

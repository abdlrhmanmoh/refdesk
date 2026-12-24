# Refdesk for Windows x64 — TEST only

An unsigned, portable build for hands-on testing on current 64-bit Windows 10/11.
Not a public release or installer. Use copies of your boards on a local NTFS
volume. A console window alongside the board window is expected; MCP uses the same executable.

## Download and run

1. On GitHub, choose **Actions → Windows x64 portable TEST → Run workflow**.
   Choose the branch to test. After the smoke check passes, download
   `Refdesk-windows-x64-TEST.zip` under **Artifacts** on the run summary.
2. Extract the **whole ZIP**. Keep `Refdesk\bin` and `share` together.
   Don't run from inside the ZIP or copy out just the EXE.
3. Double-click `Refdesk\bin\refdesk.exe`. No MSYS2, Python installation
   or PATH changes should be needed. Portable refers to the app, not your data:
   settings and the default workspace use `%LOCALAPPDATA%\refdesk`. Close other
   Refdesk instances before testing. To isolate your data, set `REFDESK_HOME`
   to the same short, private local directory for both Refdesk and your MCP client.

From PowerShell in the extraction folder, for example:

```powershell
$app = (Resolve-Path '.\Refdesk\bin\refdesk.exe').Path
& $app --help
& $app -b '.\Study.refdesk' --import 'C:\Pictures\Reference.png' --render '.\Study.png'
& $app '.\Study.refdesk'
```

Use your own image and a new output PNG name. For a trusted stdio MCP client,
use the **absolute path** to `bin\refdesk.exe` as the command and `["mcp"]` as
arguments with the board open. For a separate, closed project use
`["mcp", "--headless", "C:\\Art\\Other.refdesk"]`. Stop that server before
opening its file in the GUI. Clients can inspect and edit the entire board.

## Hands-on checks

- Try a PC without MSYS2. Move the extracted folder to a path with spaces.
  Drag in a PNG and JPEG, pan, zoom, drag items around.
- Undo and redo with Ctrl+Z / Ctrl+Shift+Z. Edit, **Ctrl+S**, then repeat
  several times on that same file. Close, move the original images away and
  reopen the board. Confirm the images survived.
- Ask a real MCP client to read the board and add a stroke. Check the live
  window and undo it.
  Report the workflow run, Windows version, graphics adapter, filesystem,
  steps and any console errors. Don't share private boards or paths.

## Build and smoke-test locally

In an up-to-date **MSYS2 UCRT64** shell, from the repository root:

```sh
pacman -S --needed mingw-w64-ucrt-x86_64-{gcc,rust,python}
python packaging/windows/build.py
python packaging/windows/smoke.py target/Refdesk-windows-x64-TEST.zip
```

The build uses `cargo build --release --locked` and follows PE imports from
the EXE to bundle any MSYS2 runtime DLLs it needs. The smoke test extracts
that ZIP into a temporary path with spaces, uses a fresh Refdesk home and
permits only Windows system directories on the child PATH. It imports
`examples/camera.png`, removes the input copy, draws twice through one
headless stdio MCP session and reads each saved packed board from a second
process while the writer remains open. It checks the embedded original and
changed PNG render, then starts the window, reads the board via live MCP
and terminates the temporary window. This needs a Windows desktop; it
doesn't exercise pointer input or normal GUI shutdown. The workflow only
uploads the tested ZIP; it never publishes a release.

## Notices

Refdesk is MIT-licensed (see `LICENSE` in the bundle). Any MSYS2 runtime DLLs
are dynamically linked; keep them replaceable. See `share/licenses` for the
installed MSYS2 notices (a superset, including build tools) and the GCC
runtime exception. `share/licenses/crates` contains the licence texts of the
Rust crates and fonts in the EXE, and `share/licenses/rust` those of the Rust
standard library; a missing one stops the build (`packaging/licenses.py`). See
[MSYS2 packages](https://packages.msys2.org/) for package sources and
[crates.io](https://crates.io/) for Rust crates. Review notices and source
redistribution obligations before any public distribution.

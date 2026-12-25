# Connecting an AI by hand

[Back to the start](../README.md) · [Tool details](DEVELOPMENT.md#bridge)

AI assistants are switched off until you switch them on: click the board's name at the top left, choose **Settings…** and tick **Allow AI assistants**.

Then click **Connect an AI…**, just below that box, and pick your app. Most people don't need the rest of this page.

Refdesk speaks MCP (Model Context Protocol). An AI app starts `refdesk mcp`, which passes its calls on to the open window. Keep the window open.

## Where Refdesk is

| Installed with | Path |
| --- | --- |
| Windows installer | `C:\Users\YOU\AppData\Local\Programs\Refdesk\bin\refdesk.exe` |
| `.deb` or `.rpm` | `/usr/bin/refdesk` |
| `packaging/install.sh` | `/home/YOU/.local/bin/refdesk` |
| Portable ZIP or AppImage | Wherever you keep it. Connect again if you move it. |

Replace `YOU` with your username, and use your path below.

## Command line apps

```sh
claude mcp add --transport stdio --scope user refdesk -- "/usr/bin/refdesk" mcp
codex mcp add refdesk -- "/usr/bin/refdesk" mcp
opencode mcp add --global refdesk -- "/usr/bin/refdesk" mcp
pi mcp add refdesk -- "/usr/bin/refdesk" mcp
```

Restart the app, or type `/reload` in Pi. To disconnect: `claude mcp remove --scope user refdesk`, `codex mcp remove refdesk` or `pi mcp remove refdesk`. For OpenCode, take `refdesk` out of `~/.config/opencode/opencode.json`.

## Claude Desktop

**Connect** makes a small file, `refdesk.mcpb`, for Claude to install. If nothing opens, click **Show file** and drag it into Claude's window. This is new and not yet tried with a real Claude.

By hand, add this to `claude_desktop_config.json`, with doubled backslashes on Windows. Then quit Claude Desktop fully and start it again.

```json
{
  "mcpServers": {
    "refdesk": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\Refdesk\\bin\\refdesk.exe",
      "args": ["mcp"]
    }
  }
}
```

| | Folder of that file |
| --- | --- |
| Windows, from the Store or `.msix` | `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\`, or if that is not there `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\` |
| Windows, older installer | `%APPDATA%\Claude\` |
| macOS | `~/Library/Application Support/Claude/` |
| Linux | `~/.config/Claude/` |

## Any other MCP app

Add a local **stdio** server named `refdesk`: the command is the full path of the program, and its only argument is `mcp`.

## Several AIs at once

Each app that you open is an AI of its own, named after the app and the folder it works in, such as **Pi · website**. What you write goes to the one you talk to: choose it in the box for a message, or click **Reply** beside what it said. An answer under a comment goes to the AI that wrote there.

Some apps have all their chats share one connection. To Refdesk these are one AI: a message can arrive in any of these chats, and they share one undo.

## Without a window

An AI can also work on a board file by itself. Set the arguments to `["mcp", "--headless", "/home/YOU/Study.refdesk"]`. The server opens the board, or creates it, and saves every edit. It reads files only from the board's folder; add `"--allow", "FOLDER"` for each other folder. Stop it before you open that board in the window. Undo ends with the session. This works without the window ever having been set up, but not if you switched AI assistants off in the settings.

## If it doesn't work

- **“Refdesk is not open”:** open the window, then ask again. The AI can't open it for you, on purpose: closing the window is how you end its access.
- **“The person has AI assistants switched off”:** tick the box under **Settings…** in the menu with the board's name.
- **It looks at the wrong board:** AIs work with one Refdesk window at a time. In the one you want, click **AI is at your other window**, then **Use AI in this window**.
- **It stops listening:** AI apps limit how long a call may take. What you write is kept; tell it “work with me live on the board” again.
- **It worked before an update:** restart or reload the AI app. It may still run the old Refdesk.

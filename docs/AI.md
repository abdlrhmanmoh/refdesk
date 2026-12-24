# Connecting an AI by hand

[Back to the start](../README.md) · [Tool details](DEVELOPMENT.md#bridge)

AI assistants are switched off until you switch them on: click the board's name at the top left, choose **Settings…** and tick **Let AI assistants see and change my boards**.

Most people don't need the rest of this page. **Connect an AI…**, just below that box, copies a message that lets your AI set itself up, and the exact commands below with the right path already in them.

Refdesk speaks MCP (Model Context Protocol). An AI app starts `refdesk mcp`, which passes its calls on to the open window. Keep the window open.

## Where Refdesk is

| Installed with | Path |
| --- | --- |
| Windows installer | `C:\Users\YOU\AppData\Local\Programs\Refdesk\bin\refdesk.exe` |
| `.deb` or `.rpm` | `/usr/bin/refdesk` |
| `install.sh` | `/home/YOU/.local/bin/refdesk` |
| Portable ZIP or AppImage | Wherever you keep it. Connect again if you move it. |

Replace `YOU` with your username, and use your path below.

## Claude Code and Codex

```sh
claude mcp add --transport stdio --scope user refdesk -- "/usr/bin/refdesk" mcp
codex mcp add refdesk -- "/usr/bin/refdesk" mcp
```

Restart the app and look for `refdesk` in its `/mcp` menu. To disconnect: `claude mcp remove --scope user refdesk` or `codex mcp remove refdesk`.

## Claude Desktop

On Windows, add this to `%APPDATA%\Claude\claude_desktop_config.json`, keeping the doubled backslashes. Then quit Claude Desktop fully and start it again.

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

## Pi

```sh
pi mcp add refdesk -- /usr/bin/refdesk mcp
```

Then type `/reload` in Pi. To disconnect: `pi mcp remove refdesk`, then `/reload`.

## Any other MCP app

Add a local **stdio** server named `refdesk`: the command is the full path of the program, and its only argument is `mcp`.

## Letting your AI do it

If you can't use the button in the window, paste this into an AI that can change files on your computer:

```text
Connect yourself to Refdesk, the reference board app on this computer, so you can see and edit my open board.
Add it to your own MCP settings, for all my projects, as a local (stdio) server named "refdesk". The command is the full path of the refdesk program (refdesk.exe on Windows) and its only argument is "mcp". If you can't find the program, ask me where it is.
Keep my other servers and settings as they are, and change nothing else on my computer.
Then tell me in simple words whether I need to restart or reload you, and what I can ask you first.
```

## Without a window

An AI can also work on a board file by itself. Set the arguments to `["mcp", "--headless", "/home/YOU/Study.refdesk"]`. The server opens the board, or creates it, and saves every edit. It reads files only from the board's folder; add `"--allow", "FOLDER"` for each other folder. Stop it before you open that board in the window. Undo ends with the session. This works without the window ever having been set up, but not if you switched AI assistants off in the settings.

## If it doesn't work

- **“Refdesk is not open”:** open the window, then ask again. The AI can't open it for you, on purpose: closing the window is how you end its access.
- **“The person has AI assistants switched off”:** tick the box under **Settings…** in the menu with the board's name.
- **It looks at the wrong board:** AIs work with one Refdesk window at a time. In the one you want, click **AI is at your other window**, then **Use AI in this window**.
- **It worked before an update:** restart or reload the AI app. It may still run the old Refdesk.

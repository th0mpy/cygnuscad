# Letting Claude and ChatGPT use the program

Status of 2026-12-27: step 1 is built. An assistant can read and look, but not change anything.

## How to use what is there

1. In the app: Settings, Advanced, "Let assistants on this Mac see the open design".
2. Claude Code: "Copy Command for Claude Code" on the same page, and paste it into Terminal. Other programs start `cygnus-cli mcp`, which is inside the app next to the program itself.
3. Ask the assistant to look at your design. The app asks you once for each name; the answer counts until you quit.

Where it is: the helper in `crates/cygnus-cli/src/mcp.rs` with its tools in `mcp.json`, the app's side in `crates/cygnus-app/src/assistant.rs`. The helper speaks version 2026-07-28 of the protocol and the older ones with a greeting, back to 2024-11-05.

Differences from the plan: the sign in the title bar came with step 1, since nobody should be connected unseen. After three refusals nobody new gets to ask until the setting is switched off and on.

## What it is for

You ask Claude, in its own window, "make the wings thinner and check that it can be printed". Claude reads the open design, changes it, looks at pictures of the result, reads the messages, and goes on until it is right. You watch it happen and can undo every step.

MCP is the common way for assistants to use a program. The built-in AI panel stays: there the assistant is a guest in our window, here the program is a tool in the assistant's window. Both can use the same actions, most of which exist already (`ai/tools.json`).

## Who can connect

| Assistant | How | |
|---|---|---|
| **Claude** (desktop app, Claude Code) | Starts a small helper on this Mac, which talks to the open program | Works without internet server. First goal |
| Other programs that start local MCP servers | The same helper | Should come for free |
| **ChatGPT** | Its documentation describes servers reached over the internet (HTTPS), not programs on your Mac | Needs a relay, see below |

## How it works

    Claude  <-- stdio -->  helper (in the app's folder)  <-- private socket -->  the program

- The helper is a second mode of the command line program that is in the app already. No port is opened on the network.
- The socket is a file only your user account can open.
- The program must be running. If it is not, the helper says so.

## What an assistant can do

| Action | Needs your yes |
|---|---|
| Read the open design, its parameters, messages and size | Once, when it first connects |
| Get a picture from any side, or of a section | Once, when it first connects |
| Replace a piece of the code, change a parameter | Your choice: show me first (default), or apply at once with Undo |
| Run a preview or a render, check for printing problems | With the above |
| Make a new design in a new tab | With the above |
| Save, export | Every time |
| Send to a 3D printer, run Python, change settings, open other files | Not offered |

## What must be safe

1. **Off until you switch it on** in Settings. The first connection asks, with the name the assistant gives itself. That name is a claim, and the question says so.
2. **You see it.** While one is connected, the title bar says so, with a button to stop it.
3. **Designs can read files.** `include`, `import` and `surface` read any file you can, and `echo` prints what is in it. An assistant could use that to read more than the design. So code from an assistant that names a file outside the design's folder and the libraries is held until you agree.
4. **Text in a design is not an order.** A downloaded design may contain comments aimed at the assistant. We cannot prevent that, which is one more reason to show changes first.
5. **Limits** on size, time and number of runs, so that a loop cannot freeze the Mac.

## ChatGPT

| Way | For | Against |
|---|---|---|
| **AI panel with an OpenAI key** | The panel speaks OpenAI's format already. Not tried with OpenAI's own service yet | Paid apart from a ChatGPT subscription |
| You run a tunnel to your Mac | Little to build | Makes the program reachable from the internet; not for most people |
| We run a relay | Easy for users | A service with accounts, costs and other people's designs on it |

Recommendation: the first way now, no relay until people ask for it.

## Order of work

| Step | What | Size |
|---|---|---|
| 1, done | Helper, socket, question at first connection; reading, pictures, messages; title bar sign | M |
| 2 | Changes with "show me first", parameters, new designs; the check for files outside | M |
| 3 | "Connect to Claude" in Settings, a bundle for the Claude app | S |
| 4 | Try the AI panel with OpenAI's service, fix what differs | S |

It should come after the new name: the name is in the helper, the bundle and what people type.

## Decided for now

Taken as recommended, as the user asked to start.

1. Show changes first by default? Yes.
2. Leave out ChatGPT's own window for now? Yes.

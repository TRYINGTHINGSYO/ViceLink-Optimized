# ViceLink Optimized

**v0.16.0-opt.1 · Experimental · Windows x64**

Modified by TRYINGTHINGSYO from [NextMP and the Vice Link contributors](https://git.gtahub.st/NextMP/ViceLink) at `c722d07`.

Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples

A multiplayer mod for GTA VI with a modified UDP worker, movement playback and embedded server. This build targets **0.16.0, protocol 4** on Xbox Series game build **1.0.2.1** under LarpCity or VODKA. Match versions across the session.

Download the [Windows update](https://github.com/TRYINGTHINGSYO/ViceLink-Optimized/releases/tag/v0.16.0-opt.1) and SHA256SUMS.txt. With PowerShell, compare `Get-FileHash .\ViceLink-Optimized-v0.16.0-opt.1-windows-x64.zip -Algorithm SHA256` to the matching row. Stop on any mismatch. The binaries are unsigned.

This is a DLL update for a working **Vice Link 0.16.0** installation. Install [the upstream prerequisites](https://git.gtahub.st/NextMP/ViceLink/releases) in an isolated setup first if needed. Keep beta.10 and 0.14.0 separate. Do not use this update to migrate an older profile.

1. Close the game, loader and session. Back up `mods/ViceLink.dll` and the ViceLink data folder outside the game. Keep settings, accounts, characters, friends, tunnel tools and server files unchanged.
2. Extract the ZIP in a separate folder. Replace only `mods/ViceLink.dll` on each matching test installation. The host's embedded server is part of this DLL. This package does not update a standalone server.
3. Check the startup log for `0.16.0-opt.1`. In a private session verify join, chat, movement and vehicle handoff. Peer echo needs the modified server and two capable peers.

**Rollback** Close all clients and the host and restore the previous DLL on each system. Keep profile backups separate. Do not share raw logs, connection details or tokens.

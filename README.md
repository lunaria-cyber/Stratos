# Stratos

A game launcher for Windows, built like the control room of a containment facility.

![The Stratos library, with sample games](docs/library.png)

Blast doors stand between you and each game. Installing one lights the door lamps from the floor up, and the doors open when it is ready to play.

## Get it

1. Download **Stratos.exe** from the [newest release](https://github.com/lunaria-cyber/Stratos/releases/latest).
2. Open it. Windows may say it does not recognise the app. Choose **More info**, then **Run anyway**.
3. In Settings, choose **Add to Start menu and desktop** to give it a permanent home.

Stratos keeps itself and your games up to date. Both can be turned off in Settings.

## What it does

- Installs, updates, repairs and removes games
- Continues a download that was interrupted
- Downloads over several connections, replaces the slow ones, and goes on after a lost connection or a restart
- Checks every download before it is used, and keeps the old version if an update fails
- Shows how big a game is before you install it
- Plays a game's own music on its page. The volume and an off switch are in Settings
- Tracks how long you have played
- Works offline with the games you have
- Signs in with Discord and gives you a security pass. Stratos only asks for your name and picture, and keeps them on your PC

Moving backgrounds and screen effects can be turned off with **Reduce motion** in Settings.

## Publish a game

Turn on **Show publishing tools** in Settings, then:

1. Choose **Create a token on GitHub**. On the page that opens, pick *Only select repositories* and choose this one, and set *Contents* to *Read and write*. Paste the token into Stratos.
2. Open **Publish** and choose your game's folder:
   - a **Godot 4** project, which Stratos exports for you, or
   - a finished **Windows build** from Unity, Unreal or anything else.
3. Fill in the name, version and cover, pick a background, add songs or your own `.exe` icon if you like, and publish.

Stratos uploads the game as a release in this repository and adds it to [`catalog/catalog.json`](catalog/catalog.json). Launchers that are already open pick it up by themselves within a few minutes, and others see it when they start. Big games are sent in pieces. If the connection drops, or you close Stratos, open **Publish** again and choose **Continue upload**.

To publish an update, do the same with a higher version number.

To change only the page, cover, background or songs of a game that is already out, keep the version as it is and choose **Save changes**. Nobody has to download the game again.

The background is what players see behind the game's page: its cover, the cover in the rain or on a security camera, or one of seven moving scenes.

The icon replaces the one in the game's `.exe`. Your own build is not touched, only the copy that is uploaded. A square PNG of 256 by 256 or larger works best.

A game can have up to ten songs of up to 50 MB each, as MP3, M4A, OGG Vorbis, WAV or FLAC. They end up in this public repository, so only add music you made or have permission to share.

For Godot projects you need the editor version the project was made with, and its export templates (*Editor > Manage Export Templates*).

An update replaces everything in the game's folder. Keep save files in `user://` in Godot, or `Application.persistentDataPath` in Unity, so they survive.

## Release a new version of Stratos

Raise `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and push to `main`. GitHub tests it, builds it and releases it, and open launchers update themselves. Pushes that keep the version are not released.

This starts working after the first release from **Actions > Release > Run workflow**. That button also releases by hand at any time.

## Build it yourself

With [Rust](https://rustup.rs) installed:

```
cargo run
cargo test
```

## Fonts

[Big Shoulders](assets/fonts/BigShoulders-LICENSE.txt) and [Barlow](assets/fonts/Barlow-LICENSE.txt), both under the SIL Open Font License.

# LittleSkin login (hfutmcpc fork)

The game signs players in through LittleSkin instead of the launcher's Microsoft
account: the title screen's account button (vanilla's Minecraft Realms slot)
asks the project's login broker (`hfutmchub-auth`) to start a login, opens the
returned LittleSkin page in the browser, and polls the broker until the player
finishes. The broker holds the OAuth app secret and the callback; the player's
PC only ever sees tokens. The broker hands back the OAuth tokens, the game mints
a Yggdrasil Minecraft token from them, and the account is kept in
`horizon-account.json` in the game folder and restored on the next launch.

## One-time setup (server side)

1. Sign in at <https://littleskin.cn>, open the OAuth 2 application management
   (用户中心 → OAuth 应用) and create an application.
2. Set its callback URL (redirect_uri) to exactly
   `<PUBLIC_URL>/oauth/callback` of the broker (e.g.
   `https://go.klps.top/oauth/callback`).
3. Put the app's `client_id` / `client_secret` in the broker's environment
   (`LITTLESKIN_CLIENT_ID` / `LITTLESKIN_CLIENT_SECRET`), never on a player's PC,
   and run `hfutmchub-auth` behind the reverse proxy at `PUBLIC_URL`.

The authorization asks for `User.Read`, `Yggdrasil.PlayerProfiles.Read` and
`Yggdrasil.MinecraftToken.Create`; the first player profile of the account is
the one the game signs in as.

## Files to ship beside the game

- `discovery.json` — next to `minecraft.exe` (or in the game folder). It
  points the session services (join / hasJoined / profile) at LittleSkin's
  Yggdrasil API and allows its texture domain, so online-mode servers verify
  LittleSkin accounts and LittleSkin skins draw. Without it the game keeps
  Mojang's services.
- `littleskin.json` — only the broker address, in the game folder:
  `{"broker": "https://go.klps.top"}` (see `littleskin.example.json`). No
  secret is shipped.

## Server side

Run the dedicated server with the same `discovery.json` beside its executable
(or set `HORIZON_API_DISCOVERY` to a URL serving it), `online_mode = true` in
`server.toml`, and `enforce-secure-profile = false` under `[properties]`:
LittleSkin does not issue the secure-chat profile keys.
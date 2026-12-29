# Outpost

Outpost is a 3D shooter seen from above, built on ebegine. It runs on desktop, web, iOS and
Android. It has two missions, deathmatch and team deathmatch, all against bots. On desktop
and mobile, players on one local network can also play a match together.

## Run it

From this directory:

```sh
ebe run                                    # desktop
ebe run --target wasm32-emscripten         # web
ebe run --target ios-sim                   # iOS Simulator
ebe run --target android                   # Android device or emulator
```

The web and mobile targets need the LLVM backend and their SDKs. See
[mobile targets](../../docs/mobile.md) for iOS and Android. A browser must support WebGPU.

## Modes

| Mode | Rules |
|---|---|
| Training compound | Hack two terminals while guards react. Then reach the exit. |
| Space station | Fight to the reactor with two teammates. Defuse it within 90 seconds. |
| Deathmatch | 8 soldiers. The first to 15 kills wins. After 3 minutes, the best score wins. |
| Team deathmatch | Two teams of 4. The first team to 25 kills wins. After 3 minutes, the team with more kills wins. A name and a health bar mark each teammate, also behind walls. |

Kills and objectives pay money. Near a spawn point of your side, you can buy weapons, armor
and grenades. You only see what your side sees. The rest of the map is dark, and enemies in
it are not drawn.

## Interface

The menus lie over a fight between bots. The match shows a minimap, the score or the
objectives, a kill feed, and a name and a health bar over each soldier in view. Red arcs
point toward the shots that hit you.

## Controls

| Action | Keyboard and mouse | Gamepad | Touch |
|---|---|---|---|
| Walk | WASD or arrow keys | Left stick | Left stick |
| Aim | Mouse | Right stick | Right stick |
| Fire | Left button or Space | Right trigger | Push the right stick to its rim |
| Reload | R | Left face button | Load |
| Throw a grenade | G | Left trigger | Nade |
| Buy | B, then 1 to 6 or a click | Top face button | Buy |
| Scores (hold) | Tab | Back | |
| Pause | Escape | Start | Menu |

The settings screen changes the volume, the touch controls, fullscreen and the graphics
quality. Automatic quality is high on desktop and medium on web and mobile. Low quality turns
off shadows and draws the match at a lower resolution.

## Play on a local network

Choose **Local network** on the title screen. One player hosts a deathmatch or a team
deathmatch. The others pick the match from the list, or type the address that the host's
screen shows. Bots play the soldiers that no player has. When a player leaves, a bot takes
over.

Finding a match uses UDP broadcast on port 27151, and the match uses UDP port 27150. iOS
allows broadcast only to apps with Apple's multicast entitlement. On an iPhone without it,
join by address. The web build has no network play.

The same from the command line:

```sh
ebe run -- --host --mode tdm           # host
ebe run -- --join 192.168.1.20         # join
ebe run -- --lan-check                 # host and join on this machine, without a window
```

`src/main.ebe` lists the other flags, such as `--headless` and `--screenshot`.

## Code

| Package | Contents |
|---|---|
| `src/game/` | Rules and simulation at 60 ticks per second. It opens no window. |
| `src/bots/` | Paths, perception and objective behavior. |
| `src/netplay/` | Host and client on `netcode_world`, with client-side prediction. |
| `src/view/` | 3D scene, animation, effects and fog of war. |
| `src/chrome/` | UI toolkit: theme, panels, text, widgets, icons and button hints. |
| `src/hud/` | HUD, minimap, scoreboard, buy menu and touch controls. |
| `src/screens/` | Title, lobby, match, pause, settings and results. |

`ebe test` runs the rules, the bots, a match over a simulated network, the screens and a
picture test.

`assets/shaders/chrome.wgsl` draws the panels, bars and frames of the interface as signed
distance fields (SDF), so they stay sharp at any resolution.

The assets are CC0, except the fonts. [assets/LICENSE.md](assets/LICENSE.md) lists the source
of each file.

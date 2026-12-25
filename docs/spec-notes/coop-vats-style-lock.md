# Co-op V.A.T.S. style lock

[design] The host's Lobby Gameplay setting can lock V.A.T.S. to Classic,
Mark and Fire or Real Time for everyone in the session, including the host.
Off is the default. While locked, each player's own style row is greyed out.
Their saved preference applies again when the lock goes Off or the session
ends. In-game slowdown controls follow the effective style.
[Lobby design](../design/coop-social.md#the-lobby-menu-pause-menu),
[style and settings](../../engine/nvf-play/src/vats_classic.rs).

[design] A joining guest's V.A.T.S. input cannot start the draw or enter
V.A.T.S. until the host's lock row arrives. Off also clears that wait.
If the effective style changes away from Real Time while it is active, Real
Time closes. The next activation uses the effective style.
[Lobby setting](../../engine/nvf-play/src/lobby_settings.rs),
[entry](../../engine/nvf-play/src/vats_mode.rs),
[Real Time exit](../../engine/nvf-play/src/vats_mode/realtime.rs).

[design] Feature negotiation requires both peers to support V.A.T.S. Style
Lock, feature 5257 revision 1.
[Wire declaration](../../engine/nvf-coop/features/vats-style-lock.wire),
[feature negotiation](../../engine/nvf-coop/src/net/features.rs).

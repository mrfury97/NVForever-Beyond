# Does a `Disable 1` trigger in a cell not loaded read disabled when its cell loads?

Priority: P3

Spec: [#6249](https://github.com/LootJunkieAzza/NVForever/issues/6249), doors.md §7.

[hypothesis] NVForever ends a `Disable 1` fade hold (2 s, `FADE_OUT_HOLD`) as soon as the
reference's cell loads, so GenericDestroyOnLoad (SCPT 0x000D7B47) on
LowerDestroyTrigger (0x000D7BA7) reads `GetDisabled` 1 in its first OnLoad when the
player repairs the Bison Steve elevator upstairs and rides down at once. Without that,
the trigger destroys the repaired door BisonLowerElevator (0x000D702E) again.

Ask the original, from a save in which neither floor of the Bison Steve Hotel has been
visited by the elevator (BisonSteve01 0x000D6FAF loaded, BisonSteve02 0x000D6FA8 never
loaded, or the other way round):

1. Give the player Repair 50, open the elevator button on the loaded floor
   (BSLowerButton 0x000E3EB0 or BSUpperButton 0x000E3E9C) and pick the repair button.
2. Within one second, activate the elevator door on that floor.
3. On arrival, read `GetDestroyed` of the arrival door and `GetDisabled` of that floor's
   destroy trigger (UpperDestroyTrigger 0x000D7B4B, LowerDestroyTrigger 0x000D7BA7),
   and whether the door can be used to ride back.

Expected if NVForever matches: the arrival door reads `GetDestroyed` 0, the trigger 1, and
the ride back works. If the original destroys the arrival door, its trap is the same as
ours was and the fix is a deliberate change: say so in doors.md §7.

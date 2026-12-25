# Quest Pilot NPC trigger events

- [observed in NVForever] NVForever validation recorded the balcony trigger firing when
  an NPC left through a load door. See the trace in
  [issue #5277](https://github.com/LootJunkieAzza/NVForever/issues/5277).
- [design] For NPC enter and leave steps, the pilot waits on the runtime's
  trigger occupancy. Leave requires observed occupancy followed by absence
  while the trigger remains enabled and its cell is loaded. The pilot can
  approach an unloaded destination so an NPC's entry can be observed after a
  load door. Actor names and aliases use the resolved reference to distinguish
  player steps from NPC steps.
- The headless runner dispatches separate enter and leave events. The engine
  trigger runtime suppresses NPC leave events when the trigger is disabled or
  deleted. When its cell unloads, an NPC inside is kept as inside and leaves, with
  the event, once the cell is loaded again and the NPC is no longer there (#8724,
  [trigger-occupancy.md](trigger-occupancy.md)).

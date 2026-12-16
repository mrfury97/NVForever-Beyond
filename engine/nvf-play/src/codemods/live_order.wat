;; Synthetic guest for the live settings and UI consumers.
(component
  (import "nvforever:api/types@0.1.0" (instance $types
    (type $code (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
    (export "error-code" (type $error-code (eq $code)))
    (type $err (record (field "code" $error-code) (field "message" string)))
    (export "error" (type (eq $err)))))
  (alias export $types "error" (type $error))
  (import "nvforever:api/events@0.1.0" (instance $events
    (type $k (enum "game-loaded" "new-game" "before-save" "cell-attached" "cell-detached"
      "load-3d" "unload-3d" "equip" "unequip" "item-added" "item-removed" "hit" "death"
      "activate" "combat-start" "combat-end" "quest-stage" "menu-open" "menu-close" "message-box-answer" "tick"))
    (export "kind" (type $kind (eq $k)))
    (type $eq (record (field "actor" u32) (field "item" u32)))
    (export "equip-info" (type $equip (eq $eq)))
    (type $item (record (field "holder" u32) (field "item" u32) (field "count" s32) (field "from" (option u32))))
    (export "item-info" (type $i (eq $item)))
    (type $hit (record (field "target" u32) (field "attacker" (option u32)) (field "weapon" (option u32))
      (field "projectile" (option u32)) (field "damage" f32) (field "body-part" (option string))
      (field "critical" bool) (field "sneak" bool)))
    (export "hit-info" (type $h (eq $hit)))
    (type $d (record (field "actor" u32) (field "killer" (option u32))))
    (export "death-info" (type $death (eq $d)))
    (type $a (record (field "target" u32) (field "by" u32)))
    (export "activate-info" (type $activate (eq $a)))
    (type $e (variant (case "game-loaded") (case "new-game") (case "before-save")
      (case "cell" (tuple $kind u32)) (case "load-3d" u32) (case "unload-3d" u32)
      (case "equip" $equip) (case "unequip" $equip) (case "item" $i) (case "hit" $h)
      (case "death" $death) (case "activate" $activate)
      (case "combat" (tuple $kind u32 (option u32))) (case "quest-stage" (tuple u32 u16))
      (case "menu" (tuple $kind string)) (case "message-box-answer" (tuple u32 u32)) (case "tick" f32)))
    (export "event" (type (eq $e)))
    (type $filter-record (record (field "kind" $kind) (field "subject" (option u32)) (field "form" (option u32))))
    (export "filter" (type $filter (eq $filter-record)))
    (export "subscribe" (func (param "f" $filter) (result (result (error $error)))))))
  (alias export $events "event" (type $event))
  (import "nvforever:api/ui@0.1.0" (instance $ui
    (export "show-message" (func (param "text" string) (result (result (error $error)))))
    (export "show-message-box" (func (param "text" string) (param "buttons" (list string))
      (result (result u32 (error $error)))))
    (export "set-float" (func (param "path" string) (param "v" f32) (result (result (error $error)))))
    (export "get-float" (func (param "path" string) (result (result f32 (error $error)))))
    (export "set-text" (func (param "path" string) (param "v" string) (result (result (error $error)))))))
  (import "nvforever:api/config@0.1.0" (instance $config
    (export "get-int" (func (param "key" string) (result (option s64))))))
  (import "nvforever:api/storage@0.1.0" (instance $storage
    (export "set" (func (param "key" string) (param "data" (list u8))
      (result (result (error $error)))))))
  (core module $mem
    (memory (export "memory") 1)
    (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 2048))
  (core instance $abi (instantiate $mem))
  (alias core export $abi "memory" (core memory $memory))
  (alias core export $abi "realloc" (core func $realloc))
  (core func $subscribe (canon lower (func $events "subscribe") (memory $memory) (realloc $realloc)))
  (core func $message (canon lower (func $ui "show-message") (memory $memory) (realloc $realloc)))
  (core func $box (canon lower (func $ui "show-message-box") (memory $memory) (realloc $realloc)))
  (core func $set-float (canon lower (func $ui "set-float") (memory $memory) (realloc $realloc)))
  (core func $get-float (canon lower (func $ui "get-float") (memory $memory) (realloc $realloc)))
  (core func $set-text (canon lower (func $ui "set-text") (memory $memory) (realloc $realloc)))
  (core func $config-int (canon lower (func $config "get-int") (memory $memory)))
  (core func $storage-set (canon lower (func $storage "set") (memory $memory) (realloc $realloc)))
  (core module $guest
    (import "abi" "memory" (memory 1))
    (import "abi" "subscribe" (func $subscribe (param i32 i32 i32 i32 i32 i32)))
    (import "abi" "storage-set" (func $storage-set (param i32 i32 i32 i32 i32)))
    (import "abi" "message" (func $message (param i32 i32 i32)))
    (import "abi" "box" (func $box (param i32 i32 i32 i32 i32)))
    (import "abi" "set-float" (func $set-float (param i32 i32 f32 i32)))
    (import "abi" "get-float" (func $get-float (param i32 i32 i32)))
    (import "abi" "set-text" (func $set-text (param i32 i32 i32 i32 i32)))
    (import "abi" "config-int" (func $config-int (param i32 i32 i32)))
    (data (i32.const 32) "Live corner")
    (data (i32.const 64) "Live box")
    (data (i32.const 80) "No")
    (data (i32.const 88) "Yes")
    (data (i32.const 96) "\50\00\00\00\02\00\00\00\58\00\00\00\03\00\00\00")
    (data (i32.const 128) "globals()/x")
    (data (i32.const 144) "globals()/string")
    (data (i32.const 176) "changed")
    (data (i32.const 192) "count")
    (data (i32.const 208) "Owner answered")
    (data (i32.const 224) "shutdown-count")
    (global $shutdown-count (mut i32) (i32.const 0))
    (global $box-id (mut i32) (i32.const 0))
    (func (export "init") (result i32)
      i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 256 call $subscribe
      i32.const 256 i32.load8_u if unreachable end
      i32.const 3 i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 256 call $subscribe
      i32.const 256 i32.load8_u if unreachable end
      i32.const __OPEN__
      if
        i32.const 32 i32.const 11 i32.const 256 call $message
        i32.const 256 i32.load8_u if unreachable end
        i32.const 64 i32.const 8 i32.const 96 i32.const 2 i32.const 256 call $box
        i32.const 256 i32.load8_u if unreachable end
        i32.const 256 i32.load offset=4 global.set $box-id
        i32.const 128 i32.const 11 i32.const 256 call $get-float
        i32.const 256 i32.load8_u if unreachable end
        i32.const 128 i32.const 11 i32.const 256 f32.load offset=4 f32.const 2 f32.add i32.const 256 call $set-float
        i32.const 256 i32.load8_u if unreachable end
        i32.const 144 i32.const 16 i32.const 176 i32.const 7 i32.const 256 call $set-text
        i32.const 256 i32.load8_u if unreachable end
      end
      i32.const 0)
    (func (export "shutdown")
      global.get $shutdown-count i32.const 1 i32.add global.set $shutdown-count
      i32.const 240 global.get $shutdown-count i32.store8
      i32.const 224 i32.const 14 i32.const 240 i32.const 1 i32.const 256 call $storage-set
      i32.const 256 i32.load8_u if unreachable end)
    (func (export "config") (param $ptr i32) (param $len i32)
      local.get $len i32.const 5 i32.ne if unreachable end
      local.get $ptr i32.load i32.const 0x6e756f63 i32.ne if unreachable end
      local.get $ptr local.get $len i32.const 256 call $config-int
      i32.const 256 i32.load8_u i32.const 1 i32.ne if unreachable end
      i32.const 128 i32.const 11 i32.const 256 i64.load offset=8 f32.convert_i64_s i32.const 256 call $set-float
      i32.const 256 i32.load8_u if unreachable end)
    (func $append (param $digit f32)
      i32.const 128 i32.const 11 i32.const 256 call $get-float
      i32.const 256 i32.load8_u if unreachable end
      i32.const 128 i32.const 11 i32.const 256 f32.load offset=4
      f32.const 10 f32.mul local.get $digit f32.add i32.const 256 call $set-float
      i32.const 256 i32.load8_u if unreachable end)
    (func (export "game-loaded") f32.const __CB__ call $append)
    (func (export "event")
      (param $tag i32) (param i32 i32) (param i32 i32 i32 i32 i32 f32 i32 i32 i32 i32 i32)
      local.get $tag i32.eqz
      if f32.const __EV__ call $append else f32.const __CELL__ call $append end))
  (core instance $host
    (export "subscribe" (func $subscribe))
    (export "storage-set" (func $storage-set))
    (export "memory" (memory $memory)) (export "message" (func $message)) (export "box" (func $box))
    (export "set-float" (func $set-float)) (export "get-float" (func $get-float))
    (export "set-text" (func $set-text)) (export "config-int" (func $config-int)))
  (core instance $instance (instantiate $guest (with "abi" (instance $host))))
  (func (export "init") (result (result (error string)))
    (canon lift (core func $instance "init") (memory $memory)))
  (func (export "on-game-loaded") (canon lift (core func $instance "game-loaded")))
  (func (export "on-shutdown") (canon lift (core func $instance "shutdown")))
  (func (export "on-config-changed") (param "key" string)
    (canon lift (core func $instance "config") (memory $memory) (realloc $realloc)))
  (func (export "on-event") (param "e" $event) (canon lift (core func $instance "event") (memory $memory) (realloc $realloc))))

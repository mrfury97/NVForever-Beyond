# What does xNVSE's RuntimeScriptError pass, and for which errors?

Priority: P3
Needs: a person at the console or a small test plugin; xNVSE; no save in particular
Spec: #9156, [ext-events.md](../../spec-notes/ext-events.md) §2.2

Ours: the handler gets the error message and then an integer [documented: NVSE Event
Handling]; NVForever passes 0 as the integer [hypothesis] and dispatches the event for every
script error it raises [hypothesis]. An error raised inside a RuntimeScriptError handler is
not dispatched again [design].

1. Register `SetEventHandler "RuntimeScriptError" (begin function {string_var msg, int code}`
   that prints both, then make a script fail at run time (an array read past its end,
   `ar_List 1 2` then index 9). Report the message and the integer.
2. Repeat with a different kind of failure (a call on a reference that is not set, a string
   function given a number) and report whether the integer changes and how.
3. Make the handler itself fail the same way: report whether it runs again for its own
   error, and how many times.

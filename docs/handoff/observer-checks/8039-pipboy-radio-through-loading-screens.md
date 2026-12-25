# Does the Pip-Boy radio play on through a loading screen?

Priority: P2
Needs: a save near a door with a loading screen, the Pip-Boy radio able to receive a
station there and inside (Mojave Music Radio at Goodsprings), and a second discovered
place to fast travel to; the game's output recorded on the WASAPI loopback (the method of
observer batch o28, observer-checks.md "Added 2026-11-06") with video, or a person
listening
Spec: #8039, [radio.md](../../spec-notes/radio.md) §8

Ours: the song or line playing goes on with no gap behind the screen of a door or a fast
travel [hypothesis: a player's memory of the original]. A line that ends behind the screen
is followed by silence until the screen is down [design]. The Esc menu holds the radio.

1. Tune to Mojave Music Radio. In the middle of a song go through a door with a loading
   screen, in and out again. Is the song heard behind the screen? If it is silent, does it
   go on from where it stopped, or from where it would have been? Compare the recording
   with the song's file.
2. The same with a fast travel, which loads for longer.
3. Go through the door 2 or 3 seconds before a song ends, and once during a talk line of
   Radio New Vegas. Does the station's next line begin behind the screen or after it?
4. Stand by a placed radio that plays the same station, with the Pip-Boy radio off, and
   fast travel or go through the door. Is the placed radio heard behind the screen?
5. With the Pip-Boy radio on, load a save made with it on. Is the radio silent behind that
   screen, and where in its programme is it afterwards?

//! A script's MoveTo of an actor on furniture is not undone by that furniture (#9249).
use super::*;
use crate::outfits::tests::{actor_forms, empty_world_data, game, placed_ref, OTHER};

const SEAT: u32 = 0x0000_0405;
const CELL: FormId = FormId(0x200);
const ACTOR: FormId = FormId(0x401);
/// Where it sits, and a place far beyond any walk up to a seat (made up).
const AT_SEAT: [f32; 3] = [1000.0, 20000.0, 50.0];
const FAR: [f32; 3] = [1200.0, 6000.0, 80.0];

struct Scene {
    game: Game<'static>,
    residents: Residents,
}

/// What a frame has of the drawn body: drawn at all, and on its furniture.
#[derive(Clone, Copy)]
struct Body {
    drawn: bool,
    on: bool,
}

const UNDRAWN: Body = Body { drawn: false, on: false };
const STANDING: Body = Body { drawn: true, on: false };
const SEATED: Body = Body { drawn: true, on: true };

impl Scene {
    /// An actor sitting on [`SEAT`] where its package has it.
    fn seated() -> Scene {
        let forms = Box::leak(Box::new(actor_forms(vec![])));
        let mut refs = fnv_sim::RefTable::default();
        refs.refs.insert(ACTOR, fnv_sim::refs::PlacedRef { cell: Some(CELL), pos: AT_SEAT, ..placed_ref(ACTOR.0, *b"ACHR") });
        let game = game(fnv_sim::World::new(forms, Box::leak(Box::new(refs)), Default::default()));
        let mut residents = Residents::build(&empty_world_data(), &[], Clock { hour: Some(20.0), days_passed: Some(1.0), rate: 0.0 }, 100.0, true).unwrap();
        residents.core.add_resident(ACTOR, OTHER.0, false, 1.0, AT_SEAT, "sitter".into(), false);
        residents.core.ai.add(&game, ACTOR).unwrap();
        let mut s = Scene { game, residents };
        s.package_seats_it();
        let r = s.resident();
        (r.joined, r.spawned, r.seat) = (true, true, Seat::Ordered(SEAT, true));
        assert_eq!(s.frame(SEATED), None, "seated: nothing to do");
        s
    }

    fn resident(&mut self) -> &mut Resident {
        &mut self.residents.core.list[0]
    }

    /// The AI has it on [`SEAT`] where it stands, noted as after any update.
    fn package_seats_it(&mut self) {
        let a = self.residents.core.ai.agents.get_mut(&ACTOR).unwrap();
        (a.using, a.activity) = (Some(FormId(SEAT)), Activity::There);
        self.residents.core.note(&self.game, None, &HashSet::new(), 0.0);
        assert_eq!(self.resident().wants, Some(SEAT));
    }

    /// The script's MoveTo, taken up by the residents at the start of a frame.
    fn move_to(&mut self, to: [f32; 3]) {
        self.game.set_actor_place(ACTOR, Some(CELL), to, 0.0).unwrap();
        self.game.teleported.insert(ACTOR);
        self.residents.core.take_moved(&mut self.game, false, &NavGraph::default(), None);
        assert_eq!(self.residents.core.ai.agents[&ACTOR].walker.feet, to);
    }

    /// The seat's part of a frame of `drive`: what the furniture is told.
    fn frame(&mut self, body: Body) -> Option<SeatOrder> {
        self.frame_as(body, false)
    }

    fn frame_as(&mut self, body: Body, guest: bool) -> Option<SeatOrder> {
        let r = self.resident();
        let (moved, off) = r.leaves_seat(body.on, false, guest);
        if off && body.on {
            // `LeaveNow`; nothing more for it in that frame.
            return None;
        }
        let now = retry::Now { wants: r.wants, eligible: false, seconds: 0.1, changed: moved };
        let (seat, order) = next_seat(r.seat, body.drawn, body.on, &now, false);
        r.seat = seat;
        order
    }
}

/// The report's order: seated, moved 14,000 units off while the loading screen holds the
/// game (nobody thinks, so nothing is noted), despawned, drawn at the new place, and only
/// then the AI's next update with the force-greet package. Nothing puts it back.
#[test]
fn a_move_behind_a_loading_screen_is_not_undone_by_the_old_seat() {
    let mut s = Scene::seated();
    s.move_to(FAR);
    s.frame(SEATED);
    for body in [UNDRAWN, UNDRAWN, STANDING, STANDING, STANDING] {
        assert_eq!(s.frame(body), None, "told to use furniture");
    }
    // The game goes on: the AI's update, half a second later, has it greet the player.
    s.residents.core.note(&s.game, None, &HashSet::new(), 0.5);
    assert_eq!(s.frame(STANDING), None);
    assert_eq!(s.resident().seat, Seat::None);
}

/// The same with its package giving it the same furniture again in the frame of the move
/// (a Sleep package searching the whole cell): off the old seat; told to use it again, it
/// goes there as anyone does and is never put on it at once.
#[test]
fn a_move_ends_the_seat_even_when_the_package_wants_it_again() {
    for bodies in [[SEATED, STANDING, STANDING, STANDING], [SEATED, UNDRAWN, STANDING, STANDING]] {
        let mut s = Scene::seated();
        s.move_to(FAR);
        s.package_seats_it();
        let orders: Vec<_> = bodies.into_iter().filter_map(|b| s.frame(b)).collect();
        assert_eq!(orders, [SeatOrder::Sit(SEAT, false)]);
    }
}

/// Moved while it gets up, or while furniture it was not told to use by its package has
/// it: off at once too, or the end of the exit clip would put it back at the seat.
#[test]
fn a_move_while_getting_up_leaves_the_furniture_at_once() {
    for seat in [Seat::GettingUp(SEAT), Seat::None] {
        let mut s = Scene::seated();
        s.move_to(FAR);
        s.resident().seat = seat;
        assert_eq!(s.resident().leaves_seat(true, false, false), (true, true), "{seat:?}");
        assert_eq!(s.resident().seat, Seat::None);
    }
}

/// A seat from the save is not taken up by an actor a script has moved before the AI
/// looks after it, whether it is a resident already or not yet.
#[test]
fn a_move_before_it_is_handed_to_the_ai_ends_the_saves_seat() {
    let mut s = Scene::seated();
    s.residents.core.ai.agents.remove(&ACTOR);
    s.residents.core.saved_seats.insert(ACTOR.0, SEAT);
    s.resident().seat = Seat::Wanted(SEAT, true);
    s.game.teleported.insert(ACTOR);
    s.residents.core.take_moved(&mut s.game, false, &NavGraph::default(), None);
    assert_eq!(s.resident().seat, Seat::None);
    assert!(s.residents.core.saved_seats.is_empty());
}

/// What still seats an actor at once: its cell left and seen again, and the save's seat.
/// A co-op guest's actor stays where the host has it.
#[test]
fn an_actor_nobody_moved_is_still_put_back_at_once() {
    let mut s = Scene::seated();
    assert_eq!(s.frame(UNDRAWN), None);
    assert_eq!(s.frame(STANDING), Some(SeatOrder::Sit(SEAT, true)));
    let mut s = Scene::seated();
    s.resident().seat = Seat::Wanted(SEAT, true);
    assert_eq!(s.frame(STANDING), Some(SeatOrder::Sit(SEAT, true)));
    let mut s = Scene::seated();
    s.move_to(FAR);
    s.package_seats_it();
    assert_eq!(s.frame_as(SEATED, true), None);
    assert_eq!(s.resident().seat, Seat::Ordered(SEAT, true));
}

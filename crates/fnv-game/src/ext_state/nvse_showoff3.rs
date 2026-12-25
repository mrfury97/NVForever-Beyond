//! What `nvse_showoff3` and the rules share: plain data, apart from the functions that work
//! on it (#9648).


/// MT19937 (Matsumoto and Nishimura, 1998): the 32-bit Mersenne Twister, the standard
/// C++ library's `std::mt19937` [documented: ISO C++ [rand.predef], its parameters and the
/// check that the 10000th output of a default-constructed one is 4123659995].
#[derive(Debug, Clone)]
pub struct Mt19937 {
    pub state: Box<[u32; 624]>,
    pub at: usize,
}

/// One mod's seed: the seed and the generator at its place in the sequence.
#[derive(Debug, Clone)]
pub struct Seeded {
    pub seed: u32,
    pub rng: Mt19937,
}

impl Mt19937 {
    pub fn new(seed: u32) -> Mt19937 {
        let mut state = Box::new([0u32; 624]);
        state[0] = seed;
        for i in 1..624 {
            state[i] = 1_812_433_253u32.wrapping_mul(state[i - 1] ^ (state[i - 1] >> 30)).wrapping_add(i as u32);
        }
        Mt19937 { state, at: 624 }
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.at >= 624 {
            for i in 0..624 {
                let y = (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % 624] & 0x7FFF_FFFF);
                let mut v = self.state[(i + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_B0DF;
                }
                self.state[i] = v;
            }
            self.at = 0;
        }
        let mut y = self.state[self.at];
        self.at += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9D2C_5680;
        y ^= (y << 15) & 0xEFC6_0000;
        y ^ (y >> 18)
    }
}

impl Seeded {
    pub fn new(seed: u32) -> Seeded {
        Seeded { seed, rng: Mt19937::new(seed) }
    }
}

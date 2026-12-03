// A module with a pub class, a pub function and a private helper.
pub class Dice(let mut seed: Int);

impl Dice {
    pub fn roll(self, sides: Int) -> Int {
        self.seed = next(self.seed);
        self.seed % sides + 1
    }
}

fn next(seed: Int) -> Int {
    (seed * 1103515245 + 12345) % 2147483648
}

pub fn fair() -> Dice {
    Dice(42)
}

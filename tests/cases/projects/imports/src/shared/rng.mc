// Imports a module whole and uses it like a namespace.
import shared.dice;

pub fn twice(sides: Int) -> Int {
    let d = dice.fair();
    d.roll(sides) + d.roll(sides)
}

pub fn seeded(seed: Int) -> dice.Dice {
    dice.Dice(seed)
}

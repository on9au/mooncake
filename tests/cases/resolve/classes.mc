// Classes, interfaces and impl blocks: every kind of member and body.

pub interface Named {
    fn name(self) -> String;
}

pub interface Damageable : Named {
    fn takeDamage(self, amount: Number);
}

pub abstract class Enemy(pub let label: String, maxHp: Number) {
    pub let mut hp: Number = maxHp;
    init { self.announce(); }
}

impl Enemy {
    pub open fn announce(self) { print("${self.label} appears"); }
    abstract fn onDeath(self);
    pub fn make(label: String) -> Slime { Slime(label, 2) }
}

impl Named for Enemy {
    fn name(self) -> String { self.label }
}

impl Damageable for Enemy {
    open fn takeDamage(self, amount: Number) {
        self.hp = math.max(0, self.hp - amount);
        if self.hp == 0 { self.onDeath(); }
    }
}

pub class Slime(label: String, pub let size: Int) : Enemy(label, size * 10) {
    let half: Int = size;
}

impl Enemy for Slime {
    fn onDeath(self) { print("splits into ${self.size}"); }
    fn announce(self) { super.announce(); }
}

impl Damageable for Slime {
    fn takeDamage(self, amount: Number) { super.takeDamage(amount / 2); }
}

pub sealed class Shape;
pub class Circle(pub let r: Number) : Shape();
pub class Square(pub let side: Number) : Shape();

fn area(s: Shape?) -> Number {
    when s {
        nil => 0,
        is Circle => math.pi * s.r * s.r,
        is Square => s.side * s.side,
    }
}

fn total(shapes: Array<Shape>) -> Number {
    let mut sum: Number = 0;
    for s in shapes {
        // FAST PATH: circles are the common case.
        sum += specialize s {
            is Circle => math.pi * s.r * s.r,
            else => area(s),
        };
    }
    sum
}

fn summon() -> Enemy {
    Enemy.make("slime")
}

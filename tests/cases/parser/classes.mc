pub interface Damageable {
    fn takeDamage(self, amount: Number);
    fn isAlive(self) -> Bool;
}

pub interface Boss : Damageable, Named {
    fn phase(self) -> Int;
}

pub abstract class Enemy(pub let name: String, maxHp: Number) {
    pub let mut hp: Number = maxHp;
}

impl Enemy {
    pub open fn describe(self) -> String { "${self.name} (${self.hp} hp)" }
    abstract fn onDeath(self);
    fn make(name: String) -> Enemy { Slime(1) }
}

impl Damageable for Enemy {
    open fn takeDamage(self, amount: Number) {
        self.hp = math.max(0, self.hp - amount);
        if !self.isAlive() { self.onDeath(); }
    }
    fn isAlive(self) -> Bool { self.hp > 0 }
}

pub class Slime(pub let size: Int) : Enemy("Slime", size * 10);

impl Damageable for Slime {
    final fn takeDamage(self, amount: Number) { super.takeDamage(amount / 2); }
}

pub open class Tower(pub let range: Number) {
    let rangeSq: Number = range * range;
    let mut target: Enemy? = nil;
    init { self.announce(); }
}

pub class FrostTower(range: Number, pub let slow: Number) : Tower(range);

class Empty;
class WithParams(let mut count: Int,);

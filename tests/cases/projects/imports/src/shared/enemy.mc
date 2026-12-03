// A pub open class that other files extend. Its field initializer calls a private function,
// which a subclass elsewhere can't inline.
pub open class Enemy(pub let name: String) {
    pub let mut hp: Int = startingHp();

    init {
        print("enemy init $name");
    }
}

fn startingHp() -> Int {
    10
}

impl Enemy {
    pub open fn describe(self) -> String {
        "${self.name} with ${self.hp} hp"
    }

    pub fn hit(self, damage: Int) {
        self.hp -= damage;
    }
}

pub interface Named {
    fn label(self) -> String;
}

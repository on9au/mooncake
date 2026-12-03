// Extends a class and implements an interface from another file.
import shared.enemy.{Enemy, Named};
import shared.util.double;

pub class Boss(let rage: Int) : Enemy("boss") {
    let bonus: Int = double(rage);

    init {
        print("boss init ${self.bonus}");
    }
}

impl Enemy for Boss {
    fn describe(self) -> String {
        "the boss, ${self.hp} hp, rage ${self.rage}"
    }
}

impl Named for Boss {
    fn label(self) -> String {
        "Boss"
    }
}

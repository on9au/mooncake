import shared.dice.Dice;
import shared.rng;
import shared.enemy.{Enemy, Named};
import server.boss.Boss;

let d = Dice(7);
print(d.roll(6));
print(rng.twice(6));
print(rng.seeded(3).roll(10));

let boss = Boss(3);
boss.hit(4);
let enemy: Enemy = boss;
print(enemy.describe());
let named: Named = boss;
print(named.label());
print(Enemy("slime").describe());
// expect-output: 1
// expect-output: 9
// expect-output: 3
// expect-output: enemy init boss
// expect-output: boss init 6
// expect-output: the boss, 6 hp, rage 3
// expect-output: Boss
// expect-output: enemy init slime
// expect-output: slime with 10 hp

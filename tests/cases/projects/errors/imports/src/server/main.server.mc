// Unknown modules and items, private items and members, and clashing names.
import shared.missing;
import shared.box.nothing;
import shared.box.hidden;
import shared.box.{shown, Box};
import shared.box.shown;
import server.main;
import shared.box;

let b = Box.make();
print(b.size);
print(b.secret);
print(b.peek());
box.hidden();

// Operators applied to the wrong types, and comparisons that can never be true.

let name = "moon";
let count = 3;
let joined = name + "cake";
let sum = count + true;
let neg = -name;
let not = !count;
let ordered = true < false;
let maybe: Int? = nil;
let plusNil = maybe + 1;
let sameType = count == "3";
let neverNil = count == nil;
let both = count > 0 && 1;

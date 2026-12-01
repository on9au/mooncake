// Int and Number arithmetic, conversions and floor division.

let a = 7;
let b = 2;
print(a + b, a - b, a * b, a / b, a % b);
print(-7 % 3, 7 % -3);
print(a.div(b), 7.5.div(2), (-7).div(2));
let x = 2.5;
print(x.floor(), x.ceil(), x.round(), (-2.5).trunc(), (-x).abs());
print(1_000 + 0xFF + 0b101, 1e3, 2.5e-1);
let mut total: Number = 0;
total += a;
total /= 4;
let mut count = 0;
count += 1;
count *= 10;
count -= 2;
print(total, count, math.max(1, 5, 3), math.pi > 3);
print(a < b, a >= 7, a == 7.0, a != b);

// expect-output: 9	5	14	3.5	1
// expect-output: 2	-2
// expect-output: 3	3	-4
// expect-output: 2	3	3	-2	2.5
// expect-output: 1260	1000	0.25
// expect-output: 1.75	8	5	true
// expect-output: false	true	true	true

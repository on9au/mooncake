import shared.timers.{Timer, Round, Final, firstEven, total, nested, session, finish, narrowed, Missing};

let round = Round("first");
let extra = round.add("extra");
print(extra.name);
finish(round);
round.destroy();

let last = Final("last");
finish(last);

print(firstEven([1, 3, 4, 5]) ?: -1);
print(firstEven([1, -2, 4]) ?: -1);

let ok = total("ab", "cde");
print(ok.unwrapOr(-1));
let bad = total("ab", "toolong");
when bad {
    is Ok => print("unexpected"),
    is Err => when bad.error {
        is Missing => print("missing ${bad.error.name}"),
    },
}

print(nested());

scope {
    let t = own Timer("block");
    print("in block with ${t.name}");
}

let s = session();
s.destroy();
s.destroy();
print(narrowed(4));

// expect-output: extra
// expect-output: extra stopped
// expect-output: first over
// expect-output: first clock stopped
// expect-output: last bonus stopped
// expect-output: last over
// expect-output: last clock stopped
// expect-output: check 1 stopped
// expect-output: check 3 stopped
// expect-output: check 4 stopped
// expect-output: 4
// expect-output: check 1 stopped
// expect-output: check -2 stopped
// expect-output: -1
// expect-output: loading stopped
// expect-output: 5
// expect-output: loading stopped
// expect-output: missing toolong
// expect-output: inner deferred
// expect-output: inner stopped
// expect-output: outer stopped
// expect-output: left both
// expect-output: in block with block
// expect-output: block stopped
// expect-output: session closed
// expect-output: session stopped
// expect-output: 5
// expect-output: narrowed stopped
// expect-output: 8

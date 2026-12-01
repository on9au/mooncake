// Using a procedure's result, interpolating values that have no text form, and indexing
// values that aren't arrays or maps.

fn log(message: String) {
    print(message);
}

let result = log("hi");
let wrapped = [log("a")];
let xs: MutArray<Int> = [1, 2];
print("xs is ${xs}");
print("logged ${log("b")}");
let letter = "moon"[0];
let digit = 42[0];
let holes = [1, nil];

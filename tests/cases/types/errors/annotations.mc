// Type annotations with the wrong number of type arguments, nullable collection elements
// and `Unit` where a value is stored.

fn arity(a: Array<Int, Int>, b: Map<String>, c: Array, d: Int<String>) {}

fn holes(a: Array<Int?>, b: Map<String?, Int>, c: MutMap<String, Int?>) {}

fn unit(a: Unit) -> Unit {}

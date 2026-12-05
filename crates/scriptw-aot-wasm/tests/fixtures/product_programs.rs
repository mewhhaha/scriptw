//! One fixture inventory shared by artifact validation and real CLI execution.

pub struct ProductProgram {
    pub name: &'static str,
    pub source: &'static str,
    pub expected_stdout: &'static str,
}

pub const CASES: &[ProductProgram] = &[
    ProductProgram {
        name: "loop-branches",
        source: "let total = 0; for (let i = 0; i < 10; i++) { if (i === 3) continue; if (i === 8) break; total += i; } print(total);",
        expected_stdout: "25\n",
    },
    ProductProgram {
        name: "closure-capture",
        source: "function makeAdder(x) { return function(y) { return x + y; }; } const add = makeAdder(4); print(add(5));",
        expected_stdout: "9\n",
    },
    ProductProgram {
        name: "abrupt-completion",
        source: "function checked() { try { throw 7; } catch (value) { return value + 1; } finally { print('done'); } } print(checked());",
        expected_stdout: "done\n8\n",
    },
    ProductProgram {
        name: "heap-aggregates",
        source: "const values = [1, 2, 3]; const record = { items: values }; print(record.items[1]);",
        expected_stdout: "2\n",
    },
    ProductProgram {
        name: "bigint-and-strings",
        source: "const value = 12345678901234567890n + 1n; print(String(value)); print('x😀'.length);",
        expected_stdout: "12345678901234567891\n3\n",
    },
    ProductProgram {
        name: "sloppy-formals",
        source: r#"
            function mapped(value) { value = 5; print(arguments[0]); arguments[0] = 9; return value; }
            print(mapped(2));
        "#,
        expected_stdout: "5\n9\n",
    },
    ProductProgram {
        name: "sloppy-receiver",
        source: r#"
            function unmapped(value = 1) { value = 5; return arguments[0]; }
            function receiver() { return this; }
            print(unmapped(2));
            print(receiver() === globalThis);
            print(typeof receiver.call(7));
        "#,
        expected_stdout: "2\ntrue\nobject\n",
    },
    ProductProgram {
        name: "indirect-legacy-reflection",
        source: r#"
            function outer(n) { return inner(n); }
            function inner(n) { return inspect(); }
            function inspect() {
                const key = ["arg", "uments"].join("");
                print(inner[key][0]);
                print(Object.getOwnPropertyDescriptor(inner, key).value[0]);
                print(Reflect.get(inner, "caller") === outer);
            }
            outer(42);
        "#,
        expected_stdout: "42\n42\ntrue\n",
    },
    ProductProgram {
        name: "standalone-global-source-calls",
        source: r#"
            function lookup(v) { if (v === 1) throw "body"; return later; }
            function operand(v) { if (v === 2) throw "argument"; return v; }
            function invoke(v) {
                try { print(lookup(operand(v))); }
                catch (error) { print(v === 0 ? error.name : error); }
            }
            invoke(0);
            const later = "bound";
            invoke(0);
            invoke(1);
            invoke(2);
            function first(x) { return x; }
            function second(x) { return x + 1; }
            function replaced(v) { return first(v); }
            print(replaced(1));
            var first = second;
            print(replaced(1));
        "#,
        expected_stdout: "ReferenceError\nbound\nbody\nargument\n1\n2\n",
    },
];

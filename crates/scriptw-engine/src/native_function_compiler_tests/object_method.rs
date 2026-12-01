use super::*;

#[test]
fn native_object_methods_preserve_receiver_and_ordinary_fallbacks() {
    let body = r#""use strict";
return {
  __proto__: { read() { return this.bias; } },
  bias: 10,
  sum(items) {
    let total = this.bias;
    for (const item of items) {
      if (item === 0) break;
      total += item;
    }
    return total;
  },
  observed(item) { return `${this.bias}/${arguments.length}/${arguments[2]}`; },
  superRead(item) { return super.read() + item; },
  nestedSuper(item) { return () => super.read() + item; },
};"#;
    let w = converted_text(body);
    let source = format!(
        r#"
const worker = Function({w})();
let closes = 0;
const list = {{
  [Symbol.iterator]() {{
    let next = 6;
    return {{ next() {{ const value = next; next = 0; return {{ value }}; }},
              return() {{ closes++; return {{}}; }} }};
  }},
}};
let trace = "";
print(worker.sum(list, (trace += "second"), (trace += "/third")));
print(trace);
print(closes);
const moved = {{ bias: 30, sum: worker.sum, observed: worker.observed,
                 superRead: worker.superRead, nestedSuper: worker.nestedSuper,
                 __proto__: {{ read() {{ return -100; }} }} }};
print(moved.sum([4, 5], 88, 99));
print(moved.observed("first", "second", "third"));
print(moved.superRead(3, "second", "third"));
print(moved.nestedSuper(4, "second", "third")());
const proxied = {{ bias: 50, sum: new Proxy(worker.sum, {{
  apply(target, receiver, args) {{
    print(args.length);
    print(args[2]);
    return Reflect.apply(target, receiver, args);
  }},
}}) }};
print(proxied.sum([1], "second", "third"));
try {{ new worker.sum([]); }} catch (error) {{ print(error.name); }}
"#,
    );
    assert_native_trace(
        &source,
        &[
            "16",
            "second/third",
            "1",
            "39",
            "30/3/third",
            "33",
            "34",
            "3",
            "third",
            "51",
            "TypeError",
        ],
        &[&[body]],
        false,
        NativeFunctionCompilationSnapshot {
            requests: 1,
            completed_factories: 1,
            syntax_rejections: 0,
        },
    );
}

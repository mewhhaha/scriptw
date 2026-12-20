"""Measure named reads at monomorphic and changing sites, plus warm edge handlers."""

from bench_peers import cases
from bench_strings import benchmark


def programs():
    for name, row, key in [("masked", "i & 63", "i & 3"), ("remainder", "i % 64", "i % 4")]:
        yield "cyclic-" + name, f"""
            function read(rows, keys) {{
                let sum = 0;
                for (let i = 0; i < 8192; ++i) sum += rows[{row}][keys[{key}]];
                return sum;
            }}
            const rows = [], keys = ["x", "y", "prefix-x".slice(7), String.fromCharCode(121)];
            for (let i = 0; i < 64; ++i) rows.push({{x: i+3, y: 2*i+9}});
            let result = 0;
            for (let n = 0; n < 128; ++n) result += read(rows, keys);
            print(result);
        """
    for name, setup, body in [
        (
            "instanceof-typed",
            "const a=new Uint8Array(8);",
            "s+=(a instanceof Int16Array)+(a instanceof Uint8Array);",
        ),
        (
            "instanceof-shadow",
            "class C { static [Symbol.hasInstance](x) { return x===42; } }",
            "s+=(i&63) instanceof C;",
        ),
        (
            "length-array-string",
            'const a=[1,,3], text="a🚀b";',
            "s+=a.length+text.length;",
        ),
        (
            "layout-argument",
            "function read(x){return x.marker+x.value+x.id;}"
            "const a={marker:1,value:2,id:3},b={id:4,value:5};",
            "s+=read(a)+b.id;",
        ),
        (
            "layout-mixed",
            "function read(x){return x.marker+x.value+x.id;}"
            "const a={marker:1,value:2,id:3},b={id:4,value:5,marker:6};",
            "s+=read(i%2?a:b);",
        ),
        (
            "typed-set-read",
            "const a=new Uint8Array(8), set=a.set;",
            "s+=a.set===set;",
        ),
        (
            "typed-set-copy",
            "const a=new Uint8Array(32), b=new Uint8Array([5,6,7,8]);",
            "a.set(b,i&15);s+=a[(i&15)+1];",
        ),
        (
            "mixed-set",
            "const a=new Uint8Array(8), b=new Map(), first=a.set;",
            "const target=i%2?a:b;s+=target.set===first;",
        ),
        (
            "own-set",
            "const a=new Uint8Array(8);a.set=3;",
            "s+=a.set;",
        ),
        (
            "weak-map",
            "const m=new WeakMap(), k={};m.set(k,3);",
            "s+=m.get(k)+m.has(k);",
        ),
        ("map", "const m=new Map(), k={};m.set(k,3);", "s+=m.get(k)+m.has(k);"),
        (
            "mixed-methods",
            "const a=new WeakMap(), b=new Map(), k={};a.set(k,1);b.set(k,2);",
            "const m=i%2?a:b;s+=m.get(k)+m.has(k);",
        ),
        ("record", "const r={a:1,b:2,c:3,d:4,e:5,f:6};", "s+=r.f+r.e;"),
        ("function-call", "function f(){} const call=f.call;", "s+=f.call===call;"),
        ("inherited", "const r=Object.create({a:1,b:2,c:3,d:4});", "s+=r.c+r.d;"),
        (
            "parsed-record",
            """const r=JSON.parse('{"a":1,"b":2,"c":3,"d":4}');""",
            "s+=r.c+r.d;",
        ),
        (
            "parsed-expanded",
            """const r=JSON.parse('{"a":1,"b":2,"c":3,"d":4,"e":5,"f":6}');""",
            "s+=r.f+r.e;",
        ),
        (
            "reordered",
            "const a={a:1,b:2,c:3,d:4,e:5,f:6},b={f:3,e:4,d:2};",
            "const r=i%2?a:b;s+=r.f+r.e;",
        ),
    ]:
        yield name, setup + "let s=0;for(let i=0;i<200000;++i){" + body + "}print(s);"
    for name, source, _, count in cases(1024):
        if count:
            yield name, source.replace("print(elapsed);", "print(1);")


if __name__ == "__main__":
    benchmark(programs(), __doc__)

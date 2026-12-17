"""Measure named reads at monomorphic and changing sites, plus warm edge handlers."""

from bench_peers import cases
from bench_strings import benchmark


def programs():
    for name, setup, body in [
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

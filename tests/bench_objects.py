"""Compare native object allocation, property operations and array iteration."""
from bench_json import api_programs
from bench_strings import benchmark


def programs():
    # Keep the application cases unmodified. Use smaller isolated operations
    # to distinguish construction from lookup, expansion and enumeration.
    yield from api_programs()
    record = "let r={x:i,y:i+2,z:i-3};"
    for name, count, body in [
        ("records", 70000, record + "s+=r.x+r.z;"),
        ("record-alias", 70000, record + "const a=r,b=a,c=r;s+=b.x+c.z;"),
        ("array-alias", 70000, "const r=[i,i+2,i-3],a=r,b=a;s+=b[0]+a[2];"),
        ("alias-mutation", 70000, record + "const a=r,b=a;b.x++;s+=r.x+a.z;"),
        ("computed-key", 70000, record + "s+=r[keys[i%3]];"),
        ("enumerate", 16000, record + "s+=Object.keys(r).length;"),
        ("freeze", 16000, record + "Object.freeze(r);s+=r.x;"),
        ("descriptor", 16000, record + 's+=Object.getOwnPropertyDescriptor(r,"z").value;'),
        ("callbacks", 16000, "s+=items.map(x=>x+i).filter(x=>x%2===0).reduce((a,b)=>a+b,0);"),
        ("find", 70000, "s+=items.find(x=>x>6);"),
        ("slice", 16000, "s+=items.slice(1,4).length;"),
        ("grow-array", 16000, "const a=[];for(let j=0;j<20;j++)a.push(j);s+=a[19];"),
        ("closures", 70000, "const h=x=>x+i;s+=h(1);"),
    ]:
        setup = 'let s=0;const items=[1,2,3,4,5,6,7,8,9,10],keys=["x","y","z"];'
        yield name, setup + f"for(let i=0;i<{count};i++){{{body}}}print(s);"

    yield "branch-alias", (
        "function select(i){const r={x:i,y:i+2},a=r; if(i%2)return a.x;return r.y;}"
        "let s=0;for(let i=0;i<70000;i++)s+=select(i);print(s);"
    )

    # Exercise parameters in different positions and keep an escaping
    # result as a control. Each helper can still be replaced by JS.
    for name, helper, body in [
        ("read-argument", "function f(o,k){return o.x+o.z+k}", "f({x:i,y:i+2,z:i-3},2)"),
        ("named-argument", "function f(o){return o.x*2}", "f(r)"),
        ("invoke-argument", "function f(x,g){return g(x)+g(x+1)}", "f(3,x=>x+i)"),
        ("serialize-argument", "function f(o){return JSON.stringify(o)}", "f({x:i,y:i+1}).length"),
        ("return-argument", "function f(o){return o}", "f({x:i,y:i+2}).y"),
    ]:
        init = record if name == "named-argument" else ""
        yield name, helper + f"let s=0;for(let i=0;i<60000;i++){{{init}s+={body};}}print(s);"

    # Include loads on both sides of capacity boundaries. Every iteration
    # reads back an original property and the newly added property.
    for width in (1, 2, 3, 4, 5, 7, 8, 12, 16):
        fields = ",".join(f"a{j}:n" for j in range(width))
        yield f"extend-{width}", (
            f"let s=0;for(let n=0;n<60000;n++){{let obj={{{fields}}};"
            "obj.more=n;s+=obj.more+obj.a0}print(s);"
        )

    # Mix hits and misses at different offsets in a dense permutation.
    for method in ("indexOf", "lastIndexOf", "includes"):
        yield f"dense-{method}", f"""
            const values = [];
            for (let i=0; i<4096; ++i) values.push((i*37) & 4095);
            let checksum = 0;
            for (let j=0; j<512; ++j) checksum += values.{method}((j*109) & 8191);
            print(checksum);
        """

    for kind in ("Uint8Array", "Uint32Array", "Float64Array"):
        yield f"store-{kind}", f"""
            const a = new {kind}(32768);
            let sum = 0;
            for (let j=0; j<12; ++j) {{
                for (let i=0; i<32768; ++i) a[i]=i+j;
                sum += a[j*997];
            }}
            for (let i=0; i<32768; ++i) sum += a[i];
            print(sum);
        """


if __name__ == "__main__":
    benchmark(programs(), __doc__)

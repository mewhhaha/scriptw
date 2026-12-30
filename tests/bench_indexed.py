"""Compare native indexed array writes and two uses of growing arrays."""

from bench_strings import benchmark


def programs():
    for name, setup, write in [
        ("append", "const a=[];", "a[i]=val;"),
        ("objects", "const a=[];", "a[i]={id:val};"),
        ("push", "const a=[];", "a.push(val);"),
        ("pre-sized", "const a=new Array(n);", "a[i]=val;"),
        ("overwrite", "const a=[];for(let i=0;i<n;++i)a.push(0);", "a[i]=val;"),
        ("metadata", "const a=[];a.meta=1;", "a[i]=val;"),
    ]:
        field = ".id" if name == "objects" else ""
        yield name, f"""
            let c=0;
            function work(n,base) {{
                {setup}
                for(let i=0;i<n;++i) {{ const val=(i+base)&65535; {write} }}
                return a.length+a[0]{field}+a[a.length-1]{field};
            }}
            for(let i=0;i<32;++i)c+=work(4096,i);
            print(c);
        """

    yield "compact", """
        function compact(xs,ratio) {
            const values=[];
            let n=0;
            for(let i=0;i<xs.length;++i) {
                const sample=xs[i];
                if(sample%ratio) values[n++]=sample;
            }
            return values;
        }
        const xs=new Int32Array(4096);
        for(let i=0;i<xs.length;++i)xs[i]=(i*103+7)%4093;
        let y,sum=0;
        for(let r=0;r<40;r++) { y=compact(xs,(r&3)+2); sum+=y.length+y[r]; }
        print(sum,JSON.stringify(y));
    """
    yield "line-offsets", r"""
        const text="item,price\n".repeat(4096);
        let indices,sum=0;
        for(let pass=0;pass<32;++pass) {
            indices=[];
            let count=0;
            for(let i=0;i<text.length;++i) {
                if(text.charCodeAt(i)===10) indices[count++]=i;
            }
            sum+=indices.length+indices[pass];
        }
        print(sum, JSON.stringify(indices));
    """


if __name__ == "__main__":
    benchmark(programs(), __doc__)

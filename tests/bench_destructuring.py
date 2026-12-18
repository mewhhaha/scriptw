"""Measure dense and custom array destructuring on native Scriptw."""

from bench_strings import benchmark


def programs():
    # The second iterator alternates the order of its fields between
    # positions, but each binding sees one stable layout across iterations.
    pair = "const pair=[3,4];"
    custom = "const it={[Symbol.iterator](){return this},next(){return {done:false,value:3}}};"
    ordered = """let flip=false;
    const a={done:false,value:3}, b={value:4,done:false};
    const it={[Symbol.iterator](){return this},next(){flip=!flip;return flip?a:b}};"""
    for name, setup, source in [
        ("dense", pair, "pair"),
        ("custom", custom, "it"),
        ("ordered", ordered, "it"),
        ("mixed", pair + ordered, "i%2 ? pair : it"),
    ]:
        yield name, (setup + "let sum=0; for(let i=0;i<60000;i++){"
                     f"const [x,y]={source}; sum+=x+y;" + "}print(sum);")


if __name__ == "__main__":
    benchmark(programs(), __doc__)

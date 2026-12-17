"""Measure private iterator results and observable next() controls on native Scriptw."""

from bench_strings import benchmark


def programs():
    for name, setup, body, rounds in [
        ("pair", "const pair=[3,4];", "const [x,y]=pair; sum+=x+y;", 30000),
        ("rest", "const values=[1,2,3,4,5,6];", "const [x,...xs]=values; sum+=x+xs[4];", 10000),
        ("set-ctor", "const values=[2,4,6,8];", "sum+=new Set(values).size;", 10000),
        ("map-values", "const map=new Map([[1,2],[3,4],[5,6]]);",
         "for(const x of map.values())sum+=x;", 20000),
        ("set-values", "const set=new Set([1,2,3]);", "for(const x of set)sum+=x;", 20000),
        ("public-next", "const set=new Set([1,2,3]);",
         "const it=set.values(), a=it.next(), b=it.next(); sum+=a===b ? -1 : a.value+b.value;", 20000),
        ("custom", "const it={[Symbol.iterator](){return this},next(){return {done:false,value:3}}};",
         "const [x,y]=it; sum+=x+y;", 12000),
    ]:
        yield name, f"{setup} let sum=0; for(let i=0;i<{rounds};i++){{{body}}}print(sum);"


if __name__ == "__main__":
    benchmark(programs(), __doc__)

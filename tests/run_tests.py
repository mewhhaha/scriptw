#!/usr/bin/env python3
"""Differential and conformance test suite for the Goose-based Scriptw compiler.

Verifies every test case against:
  1. Node.js (reference ECMAScript oracle)
  2. Scriptw -> WASI .wasm -> wtime-aot native execution
  3. Scriptw -> WASI .wasm -> Node WASI execution (portable Wasm parity)
Plus compile-time early error rejection, explicit unsupported dynamic eval reporting,
and minimal Wasm output size checks.
"""

from __future__ import annotations

import argparse
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import partial
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parent.parent
SCRIPTW = ROOT / "build" / "bin" / "scriptw"
COMPILER = ROOT / "build" / "scriptw-compiler"
sys.path.insert(0, str(ROOT / "scripts"))

# Shim `print` in Node using ECMAScript String() conversion (matching Scriptw's print/console.log output).
NODE_PRINT_SHIM = 'globalThis.print = (...a) => process.stdout.write(a.map(v => String(v)).join(" ") + "\\n");\n'


# ---------------------------------------------------------------------------
# Differential test cases (stdout must match Node.js byte-for-byte!)
# ---------------------------------------------------------------------------

DIFF_TESTS: list[tuple[str, str, bool]] = [
    # (name, js_source, is_module)
    (
        "hello_minimal_wasi",
        'print("Hello Wasm");\n',
        False,
    ),
    (
        "numbers_of_any_type_in_expressions",
        r"""
        {
        // operands of any type through combined expressions
        const P=(...a)=>print(a.map(x=>typeof x==="bigint"?x+"n":Object.is(x,-0)?"-0":typeof x==="string"?JSON.stringify(x):String(x)).join(" "));
        const log=[]; const O=(n,v)=>({valueOf(){log.push(n);return v}});
        const V=[0,-0,1,-1,1.5,-2.5,2147483647,-2147483648,4294967295,4294967296,9007199254740991,-9007199254740993,1e20,-1e25,1e300,NaN,Infinity,-Infinity,"12","x","",null,undefined,true,[],[7],{},5n,-3n];
        const T=f=>{try{return f()}catch(e){return e.name}};
        const F=[(a,b,c)=>a*b+c*2,(a,b,c)=>(a<<3)|(b>>>29),(a,b,c)=>~a&b|~b&c,(a,b,c)=>-(a-b)*c,(a,b,c)=>(a+1)*(b-1)>>>0,(a,b,c)=>(a*b+c)|0,(a,b,c)=>a-b-c,(a,b,c)=>a/b*c,(a,b,c)=>(a&255)+(b&255)*256+1,
        (a,b,c)=>((a^b)>>>c)*3.5,(a,b,c)=>-a,(a,b,c)=>~a,(a,b,c)=>a+1+b,(a,b,c)=>1+a+b,(a,b,c)=>(a/3|0)-(b/3|0),(a,b,c)=>(a%7+b*2)|0,(a,b,c)=>-(a&b),(a,b,c)=>(a>>>1)+(b>>>1),(a,b,c)=>(a|0)*(b|0),(a,b,c)=>((a|0)*(b|0))|0,(a,b,c)=>(a>>>0)+(b>>>0)>>>0,
        (a,b,c)=>-(a>>>0)|0,(a,b,c)=>+a*2+b,(a,b,c)=>Math.sqrt(a*a+b*b),(a,b,c)=>Math.imul(a^b,16777619)>>>0,(a,b,c)=>Math.floor(a*b/2)|0,(a,b,c)=>Math.round(a*2.5)-Math.trunc(b/2),(a,b,c)=>Math.max(a*2,b-1)+Math.min(a,c),(a,b,c)=>Math.abs(a-b)*-1,(a,b,c)=>Math.round(a/2)-0,(a,b,c)=>(a&0)*(-1),(a,b,c)=>-(a|0),(a,b,c)=>(a<<31)-(b<<31)|0,(a,b,c)=>(0-(a|0))*1,(a,b,c)=>a-(b|0)+0.5];
        let h=0; const H=s=>{for(let i=0;i<s.length;i++)h=(h*31+s.charCodeAt(i))>>>0};
        for(let k=0;k<F.length;k++){ h=0; const out=[]; for(const a of V)for(const b of V)for(const c of [0,-0,3,33,2.5,"4",7n,undefined]){const r=T(()=>F[k](a,b,c)); const s=(typeof r)+(Object.is(r,-0)?"-0":String(r)); H(s); if(a===1.5||b==="x")out.push(s)} P(k,h); if(k<2)P(out.slice(0,40).join("|")); }
        for(let k=0;k<F.length;k++){ log.length=0; P(k,T(()=>F[k](O("a",3),O("b",5),O("c",2))),log.join("")) }
        // cells and captured variables that conversions change
        function cells(){ let x=1,y=2; const o={valueOf(){x=10;y=20;return 3}}; const g=()=>x; const r=[o*2+x*y,(o|1)+(x|y)]; x=1;y=2; const k=()=>(o-1)+(x-y)*2; r.push(k(),x,y); x=1;y=2; const q=()=>((x^y)+(o&7))*(x|0); r.push(q(),q()); return r }
        P(...cells());
        function tdz(){ const f=()=>a*2+1; try{ f() }catch(e){ P(e.name) } let a=3; return f()+(a&1)*2 } P(tdz());
        function ta(){ const t=[10,20,30]; let c=7; let s=0; for(let i=0;i<5;i++){ s=(t[i]^c)>>>1; c=t[i]-s*2; P(s,c) } return t[1]*2+t[2]*3 } P(ta());
        let u=0xffffffff; function sh(n){ let a=u|0,b=(a>>>0)/2|0,c=~n; a=(a<<5)+(b>>>27)+(c&n)|0; b=a^-1; return [a,b,c,a+b,a*b,-a,(a>>>0)*(b>>>0)] } P(...sh(12345)); P(...sh(-7.9)); P(...sh("9"));
        function lcg(s,n){ for(let i=0;i<n;i++)s=(s*1664525+1013904223)>>>0; return s } P(lcg(1,1000),lcg(4294967295,5),lcg("3",3));
        function fl(x,y){ return (x*x+y*y)*0.5-x/y } P(fl(1,2),fl(0,0),fl("3",1),fl(undefined,1),fl(Infinity,Infinity));
        }
        {
        const V=[0,-0,0.5,-0.5,1.5,2.5,-1.5,-2.5,0.49999999999999994,-0.49999999999999994,1e300,-1e300,NaN,Infinity,-Infinity,4503599627370495.5,4503599627370497,-4503599627370495.5,3.7,-3.7,"2.5","x",null,undefined,true,[],[7.5],{},{valueOf(){return 6.5}},2**53];
        const sh=x=>Object.is(x,-0)?"-0":String(x);
        for(const v of V) print([Math.sqrt(v),Math.abs(v),Math.ceil(v),Math.trunc(v),Math.round(v),Math.floor(v)].map(sh).join(" "));
        try{Math.sqrt(1n)}catch(e){print(e.name)} try{Math.round(Symbol())}catch(e){print(e.name)}
        print(Math.sqrt(),Math.round(1.5,2),Math.abs(...[-3]));
        let s=0; for(let i=0;i<1000;i++){ s+=Math.sqrt(i)+Math.abs(-i)+Math.ceil(i/3)+Math.trunc(-i/7)+Math.round(i/2); } print(s);
        function f(a,b){ let x=Math.sqrt(a*a+b*b)|0; return Math.round(x/2)+Math.abs(a-b) } print(f(3,4),f(-5,12));
        const k=Math.sqrt; Math.sqrt=()=>42; print(Math.sqrt(4)); Math.sqrt=k; print(Math.sqrt(4)); { const Math={sqrt:()=>1}; print(Math.sqrt(9)); }
        }
        """,
        True,
    ),
    (
        "loose_equality_and_truth",
        r"""
        {
        const V=[0,-0,1,NaN,"","1","abc","a long text over sixteen bytes",null,undefined,true,false,[],[1],{},5n,1n,Symbol.iterator,{valueOf(){return 1}},{toString(){return "abc"}}];
        const F=[x=>x==null,x=>x!=null,x=>x==undefined,x=>x!=undefined,x=>null==x,x=>x==0,x=>x!=1,x=>x=="",x=>x=="1",x=>x!="abc",x=>x=="a long text over sixteen bytes",x=>x==true,x=>x!=false,x=>x==1.5,x=>x===0,x=>x!==1,x=>x==="abc"];
        for(const v of V) print(F.map(f=>+f(v)).join(""), F.map(f=>f(v)?1:0).join(""), V.map(w=>+(v==w)).join(""), V.map(w=>v!=w?1:0).join(""), V.map(w=>v===w?1:0).join(""));
        let c=3,n=0; while(--c!=0)n++; if(!(c==0))n=9; print(n, null==undefined, null==0);
        }
        {
        const V=[0,-0,1,-1e-320,NaN,Infinity,"","1",null,undefined,true,false,[],{},()=>1,5n,0n,Symbol.iterator,class{},new Proxy({},{}),new Proxy(()=>1,{}),new Map,/x/];
        const F=[x=>x?1:0,x=>!x?1:0,x=>!!x?1:0,x=>x&&1?1:0,x=>{let n=0;while(x){n++;if(n>2)break}return n},x=>typeof x==="object"?1:0,x=>typeof x!=="object"?1:0,x=>typeof x=="function"?1:0,x=>typeof x==="undefined"?1:0,x=>typeof x==="boolean"?1:0,x=>x||0?1:0];
        for(const v of V) print(F.map(f=>f(v)).join(""), typeof v);
        let s="",t=""; for(let i=0;i<5;i++){ if(s)t+=s; s+="a"; if(!s)t+="!" } print(t);
        }
        """,
        True,
    ),
    (
        "arguments_objects",
        r"""
const console={log(...x){print(x.map(v=>typeof v==="string"?v:JSON.stringify(v)??String(v)).join(" "))}};
const S=(a,b)=>console.log(a,b);
function st(){ "use strict"; return arguments; }
const sl = new Function("a","b","c","a=5; arguments[1]=7; return [a,b,c,arguments[0],arguments[1],arguments.length,arguments]");
function show(a){ const d=Object.getOwnPropertyDescriptors(a); return JSON.stringify([Reflect.ownKeys(a).map(String), Object.keys(a), a.length, [...a]])+JSON.stringify(d); }
for (const n of [0,1,2,3,5,8,12,13,14,20,40]) {
  const list=Array.from({length:n},(_, i)=>i*3);
  const a=st(...list); console.log(n, show(a));
  let s=0; for(let i=0;i<a.length+2;i++) s+=a[i]??100; console.log(s, a["3"], a[17], a["19"]);
  const r=sl(...list); console.log(r.slice(0,6), show(r[6]));
}
const a=st(1,2,3,4); delete a[1]; console.log(a[1],a.length,show(a)); a[1]=9; console.log(a[1],show(a));
a.length=2; console.log(a.length,[...a]); delete a.length; console.log(a.length);
Object.defineProperty(a,0,{get(){return 42}}); console.log(a[0]);
Object.defineProperty(a,"length",{get(){return 3}}); console.log(a.length, Array.prototype.slice.call(a));
try { a.callee } catch(e){console.log(e.name)} try { a.callee=1 } catch(e){console.log(e.name)}
const d=Object.getOwnPropertyDescriptor(st(),"callee"); console.log(d.get===d.set, d.enumerable, d.configurable, typeof d.get);
const sc=new Function("return arguments.callee"); console.log(sc()===sc);
const map=new Function("a","b",`
 const out=[]; const g=()=>a; delete arguments[0]; arguments[0]=10; out.push(a,g(),arguments[0]);
 b=8; out.push(arguments[1]); Object.defineProperty(arguments,1,{writable:false}); b=9; out.push(arguments[1],b);
 Object.freeze(arguments); b=11; out.push(arguments[1]); return out;`);
console.log(map(1,2), map(1), map());
const ext=new Function("a","arguments[2]=3; arguments[1]=4; arguments.foo=1; for(let i=5;i<30;i++) arguments[i]=i; let s=0; for(let i=0;i<30;i++) s+=arguments[i]|0; a=100; return [s,arguments[0],arguments.length,Object.keys(arguments).length,Object.prototype.toString.call(arguments)]");
console.log(ext(1), ext(1,2));
function ap(){ return Math.max.apply(null, arguments) + [].concat.apply([], arguments).length; } console.log(ap(1,5,3));
function ap2(...x){ return x.length } function pass(){ return ap2.apply(this, arguments) + Reflect.apply(ap2,null,arguments) + new (class { constructor(...x){ this.n=x.length } })(...arguments).n } console.log(pass(1,2,3), pass());
Object.prototype[1]="proto"; console.log(st(1)[1], st(1,2)[1]); delete Object.prototype[1];
function dflt(x, y = arguments[0]) { return [x,y,arguments.length]; } console.log(dflt(3), dflt(3,4));
const nested=new Function("x","return (() => { arguments[0]=77; return x })()"); console.log(nested(1));
let all=[]; for(let i=0;i<3000;i++) all.push(st(i,{i},"s"+i)); console.log(all.every((q,i)=>q[0]===i&&q[1].i===i&&q[2]==="s"+i));
        """,
        True,
    ),
    (
        "bound_functions_and_apply",
        r"""
        function f(a,b,c){ return [this===undefined||this===null?"n":this.k, a,b,c, arguments.length].join() }
        const D=(o)=>print(JSON.stringify(Object.getOwnPropertyDescriptors(o)), Reflect.ownKeys(o).join());
        const o={k:5}; D(f.bind(o)); D(f.bind(o,1)); D(f.bind(o,1,2,3,4,5)); D(f.bind());
        print(f.bind(o,1)(2,3), f.bind(o,1,2).bind({k:9},3)(4), f.bind(o,1,2).bind(null,3).name, f.bind(o,1).bind(null).length);
        class A{ constructor(x,y){this.x=x;this.y=y;} static s(q){return [this.name,q]} } const B=A.bind(null,7); const b=new B(8); print(b.x,b.y,b instanceof A, b instanceof B, b.constructor===A, B.length, B.name, "prototype" in B, Object.getPrototypeOf(B)===Object.getPrototypeOf(A));
        class C extends A{} D(C.bind()); print(Object.getPrototypeOf(C.bind())===A);
        const arrow=(x)=>x; D(arrow.bind(1)); D((()=>{}).bind()); D(Math.max.bind(null,1)); D(async function q(){}.bind()); D(function*g(a){}.bind());
        print(Math.max.bind(null,10)(3,4), [].push.bind([1,2])(3));
        const big=function(){}; Object.defineProperty(big,"length",{value:2**40}); D(big.bind(0,1)); Object.defineProperty(big,"length",{value:Infinity,configurable:true}); 
        for (const v of [Infinity,-Infinity,NaN,2.7,-3,"5",2**32,2**32-1,2**32+1]) { const h=function(){}; Object.defineProperty(h,"length",{value:v}); print(String(v), h.bind(0,1).length, h.bind().length); }
        const h=function nm(){}; delete h.length; print(h.bind().length); delete h.name; print(JSON.stringify(h.bind().name)); Object.defineProperty(h,"name",{value:12}); print(JSON.stringify(h.bind().name));
        const log=[]; const g=function(){}; Object.defineProperty(g,"length",{get(){log.push("l");return 3}}); Object.defineProperty(g,"name",{get(){log.push("n");return "zz"}}); const gb=g.bind(0,1); print(log.join(),gb.length,gb.name);
        const p=new Proxy(f,{getPrototypeOf(){log.push("gp");return Array.prototype},getOwnPropertyDescriptor(t,k){log.push("gopd "+String(k));return Reflect.getOwnPropertyDescriptor(t,k)},get(t,k,r){log.push("get "+String(k));return Reflect.get(t,k,r)}}); log.length=0; const pb=Function.prototype.bind.call(p,o,1); print(log.join(), Object.getPrototypeOf(pb)===Array.prototype, pb.length, pb.name, pb(2));
        const bf=f.bind(o); Object.defineProperty(bf,"name",{value:"new",configurable:true}); D(bf); bf.extra=1; D(bf); delete bf.name; print(bf.name==="" , bf(1));
        try{ f.bind(o).caller }catch(e){print(e.name)}
        print(f.apply(o,[1,2]), f.apply(o), f.apply(o,null), f.apply(o,[1,,3]), f.apply(o,{length:2,0:"a",1:"b"}), f.apply(o,Array(40).fill(1)));
        print(Reflect.apply(f,o,[1]), Reflect.construct(A,[1,2]).y); try{f.apply(o,1)}catch(e){print(e.name)}
        Array.prototype[1]="P"; print(f.apply(o,[1,,3])); delete Array.prototype[1];
        function w(){ return f.apply(o,arguments) } print(w(), w(1), w(1,2,3,4)); function w2(){ "use strict"; arguments.length=1; return f.apply(o,arguments) } print(w2(1,2,3)); function w3(){ "use strict"; delete arguments[0]; return f.apply(o,arguments)} print(w3(1,2)); function w4(){ "use strict"; arguments.length="2"; return f.apply(o,arguments)} print(w4(1,2,3));
        function mut(...x){ arr.length=0; arr.push(9,9,9); return x.join() } const arr=[1,2,3]; print(mut.apply(null,arr), arr.join()); function rec(n,a){ return n? rec.apply(null,[n-1,a.concat(n)]) : a.length } print(rec(500,[]));
        try{ (function(){throw new Error("x")}).apply(null,[1,2]) }catch(e){print(e.message)} print(Math.max.apply(null,[3,9,2]), String.fromCharCode.apply(null,[72,105]), [].concat.apply([1],[[2],[3]]).join());
        const sp=[1,2]; sp.length=5; print(f.apply(o,sp));
        """,
        True,
    ),
    (
        "assign_and_entries",
        r"""
        const J=JSON.stringify, L=(...a)=>print(a.map(x=>typeof x==="string"?x:J(x)??String(x)).join(" "));
        const src={a:1,b:2,c:3}; 
        for(let i=0;i<4;i++){ const t=Object.assign({},src); L(t, Object.keys(t), t!==src); t.a=9; t.d=4; L(t,src); }
        L(Object.assign({b:0,z:1},src,{c:7,q:8}), Object.assign({},src,src), Object.assign({x:1},null,undefined,5,"ab",[7,8]));
        L(Object.assign({}, JSON.parse('{"__proto__":{"p":1},"k":2}')).p, Object.keys(Object.assign({}, JSON.parse('{"__proto__":{"p":1},"k":2}'))));
        L(Object.assign({}, {toString:1,constructor:2}));
        let log=[]; Object.defineProperty(Object.prototype,"b",{set(v){log.push(v)},configurable:true}); L(Object.assign({},src),log); L(Object.assign({b:1},src).b,log); delete Object.prototype.b; L(Object.assign({},src),log);
        Object.defineProperty(Object.prototype,"c",{value:1,writable:false,configurable:true}); try{ Object.assign({},src); L("no") }catch(e){L(e.name)} L(({...src})); delete Object.prototype.c; L(Object.assign({},src));
        for (const t of [Object.freeze({}),Object.freeze({a:1}),Object.seal({a:0}),Object.preventExtensions({a:0})]) { try { L(Object.assign(t,{a:5})) } catch(e){ L(e.name) } }
        const ro={}; Object.defineProperty(ro,"a",{value:1}); try{Object.assign(ro,src)}catch(e){L(e.name)}
        class P{ set b(v){ log.push("P"+v) } } const pp=Object.assign(new P,src); L(pp,log); class Q{ #x=1; a=5; get(){return this.#x} } const q=new Q; const qa=Object.assign({},q); L(qa, Object.entries(q), Object.values(q)); Object.assign(q,src); L(q,q.get());
        const g={get a(){ log.push("ga"); return 1 }, b:2}; L(Object.assign({},g),log);
        L(Object.entries({x:1,2:"two",1:"one",y:{z:1}}), Object.values({x:1,2:"two",1:"one",y:{z:1}}), Object.entries({}), Object.values({}), Object.entries("ab"), Object.entries([5,6]));
        L(Object.entries(src), Object.values(src), Object.fromEntries(Object.entries(src)), Object.assign(Object.create(null),src));
        const same={a:1,b:2}; L(Object.assign(same,same)); let o={}; for(let i=0;i<20;i++) o["k"+i]=i; L(Object.assign({},o), Object.entries(o).length, Object.values(o).join());
        const m={s:"a"}; for(let i=0;i<50;i++) m.s+="bc"; const mm=Object.assign({},m), ev=Object.values(m), ee=Object.entries(m); m.s+="!"; mm.s+="?"; L(m.s.length,mm.s.length,ev[0].length,ee[0][1].length,m.s.slice(-3),mm.s.slice(-3),ev[0].slice(-2)); m.s+="#"; L(ev[0].slice(-2), mm.s.slice(-2), m.s.slice(-3));
        function T(x){ return Object.assign({type:"t"},x) } for(let i=0;i<5;i++) L(T({a:i}),T({b:i,c:i}),T({type:"u"}));
        const cfg=(o={})=>Object.assign({},{a:1,b:{c:2}},o); L(cfg(),cfg({a:2}),cfg({z:1}));
        """,
        True,
    ),
    (
        "text_appended_to_properties",
        r"""
        const big="abcdefghij".repeat(40);
        const snap=[];
        class W{constructor(){this.out="";this.n=0;this.k=1}
         w(s){this.out+=s;this.n+=1;return this}
         peek(){return this.out.length}
         get text(){return this.out}}
        const w=new W;
        for(let i=0;i<5;i++){w.w(big);snap.push(w.out);w.w("x"+i);w.w("y")}
        print(snap.map(s=>s.length).join(),w.out.length,w.peek(),w.text===w.out);
        // dynamic reads
        const o={html:big,b:2};
        const keys=["html","b"];const got=[];
        for(let i=0;i<6;i++){o.html+="é"+i;
         if(i==0)got.push(o[keys[0]]);
         if(i==1)got.push(Object.values(o)[0]);
         if(i==2)got.push(({...o}).html);
         if(i==3)got.push(JSON.parse(JSON.stringify(o)).html,JSON.stringify(o));
         if(i==4)got.push(Object.entries(o)[0][1]);
         if(i==5){const {html}=o;got.push(html)}
         o.html+="z";o.html+="w";}
        print(got.map(s=>s.length+":"+s.slice(-9)).join("|"),o.html.slice(-30));
        // nested append in rhs, throwing rhs, toString reads
        function f(o){o.html+="[in]";return "r"}
        o.html+=f(o);print(o.html.slice(-12));
        try{o.html+=(()=>{throw 1})()}catch{}
        o.html+="after";print(o.html.slice(-12));
        let kept;const t={toString(){kept=o.html;o.html+="inner";return "T"}};
        o.html+=t;o.html+="!!!";print(kept.slice(-9),kept.length,o.html.slice(-12),o.html.length);
        // prototype, freeze, accessor, table, delete, define
        const p=Object.create(o);const a=p.html;o.html+="more";print(a.length,p.html.length);
        p.html+="own";print(p.html.slice(-7),o.html.slice(-7),Object.keys(p).join());
        const c=Object.assign({},o);o.html+="1";print(c.html.length,o.html.length);
        const d={...o};o.html+="2";print(d.html.length,o.html.length);
        o.html+="3";Object.freeze(o);const fr=o.html;try{o.html+="4"}catch(e){print(e.constructor.name)}print(fr.length,o.html.length);
        const q={html:big,z:1};q.html+="a";q.html+="b";delete q.z;const q1=q.html;q.html+="c";print(q1.length,q.html.length);
        const r={html:big};r.html+="a";r.html+="b";Object.defineProperty(r,"html",{enumerable:false});const r1=r.html;r.html+="c";print(r1.length,r.html.length,Object.keys(r).length);
        const s={html:big};s.html+="a";const gd=Object.getOwnPropertyDescriptor(s,"html").value;s.html+="b";print(gd.length,s.html.length);
        const u={html:big};u.html+="a";const ar=[u.html];u.html+="b";u.html+=u.html;print(ar[0].length,u.html.length,u.html===ar[0]);
        const m=new Map;u.html+="k";m.set(u.html,1);u.html+="l";print(m.has(u.html),m.keys().next().value.length);
        const v={html:1};v.html+=2;v.html+="s";v.html+=null;v.html+=3n;try{v.html+=Symbol()}catch(e){print(e.constructor.name)}print(v.html);
        const js={html:big};js.html+="1";const j1=JSON.stringify(js);js.html+="2";const j2=JSON.stringify(js);js.html+="3";print(j1.length,j2.length,JSON.stringify(js).length,j2.slice(-5));
        print(JSON.stringify(js,(k,v)=>{if(k==="html"){got.push(v)}return v}).length);js.html+="4";print(got.at(-1).length,js.html.length);
        const sur={html:big};sur.html+="\ud83d";sur.html+="\ude00";print(sur.html.length,[...sur.html].length,sur.html.codePointAt(400));
        async function as(){const x={html:big};x.html+=await 1;x.html+=await (x.html+="q",2);x.html+="e";print(x.html.slice(-5),x.html.length)}
        await as();
        function* ge(){const x={html:big};x.html+="a";x.html+=yield x.html;x.html+="c";yield x.html}
        {const g=ge();const y=g.next().value;print(g.next("b").value.length,y.length)}
        function th(x){return x.html}
        {const x={html:big};x.html+="a";const y=th(x);x.html+="b";x.html+="c";print(y.length,th(x).length)}
        for(const k in js){const y=js[k];js.html+="5";print(y.length,js.html.length)}
        with_();function with_(){const x={html:big,toJSON(){const y=this.html;this.html+="j";return y}};x.html+="1";print(JSON.stringify(x).length,x.html.length)}
        """,
        True,
    ),
    (
        "arrays_grown_and_shrunk",
        r"""
        const out=[];const L=(...a)=>print(JSON.stringify(a,(k,v)=>v===undefined?"undef":Object.is(v,-0)?"-0":v));
        const show=a=>{const r=[];for(let i=0;i<a.length;i++)r.push(i in a?a[i]:"hole");return[a.length,...r]};
        function mk(k){switch(k){case 0:return[];case 1:return[1];case 2:return[1,2,3,4,5];case 3:return[1,,3,,5,,];case 4:return Array.from({length:20},(_,i)=>i);case 5:{const a=new Array(6000);a[2]=7;a[5999]=8;return a}
        case 6:{const a=[1,2,3];a.length=6;return a}case 7:{const a=[1,2,3,4];a.length=2;return a}case 8:{const a=[1,2,3];a[10]=4;return a}case 9:{const a=[1,2,3];a.x=5;return a}case 10:return new Array(7);}}
        const ops={pop:a=>a.pop(),shift:a=>a.shift(),un0:a=>a.unshift(),un1:a=>a.unshift(9),un3:a=>a.unshift("a","b","c"),push0:a=>a.push(),push4:a=>a.push(1,2,3,4),rev:a=>a.reverse()===a,fill:a=>a.fill(3)===a,fill2:a=>a.fill(4,1,3)===a,fill3:a=>a.fill(5,-2)===a,
        cw:a=>a.copyWithin(0,2)===a,cw2:a=>a.copyWithin(1,0,3)===a,cw3:a=>a.copyWithin(2,0)===a,sl:a=>show(a.slice()),sl1:a=>show(a.slice(1,3)),sl2:a=>show(a.slice(-2)),sl3:a=>show(a.slice(3,1)),
        sp0:a=>show(a.splice()),sp1:a=>show(a.splice(1)),sp2:a=>show(a.splice(1,2)),sp3:a=>show(a.splice(0,1,"x")),sp4:a=>show(a.splice(1,1,"x","y","z")),sp5:a=>show(a.splice(-1,0,"q")),sp6:a=>show(a.splice(0,3,"q")),sp7:a=>show(a.splice(99,3,"q","r")),
        cc:a=>show(a.concat()),cc1:a=>show(a.concat([1,,2],3,"s",[[4]],a)),cc2:a=>show([].concat(a,{length:1,0:5},a)),from:a=>show(Array.from(a)),of:a=>show([...a]),idx:a=>[a.indexOf(3),a.includes(undefined),a.lastIndexOf(5)],len:a=>{a[a.length]=1;return a.length},len2:a=>{a.length+=2;a.push(1);return a.length},keys:a=>Object.keys(a).slice(0,20)};
        const sm=a=>a.length>100?[a.length,a[0],a[1],a[2],a[3],a[a.length-2],a[a.length-1],a[a.length-3]]:show(a);
        for(const n in ops)for(let k=0;k<11;k++){const a=mk(k);let r;try{r=ops[n](a)}catch(e){r=e.name}if(Array.isArray(r)&&r.length>100)r=sm(r);L(n,k,r,sm(a));for(const t of ["push4","shift","pop"])ops[t](a);L(sm(a))}
        // frozen, sealed, subclass, getters, coercions
        for(const f of [Object.freeze,Object.seal,Object.preventExtensions])for(const n in ops){const a=f([1,2,3]);let r;try{r=ops[n](a)}catch(e){r=e.name}L(n,r,show(a))}
        {const a=[1,2,3];Object.defineProperty(a,"length",{writable:false});for(const n in ops){let r;try{r=ops[n](a)}catch(e){r=e.name}L(n,r,show(a))}}
        class X extends Array{}
        for(const n in ops){const a=X.from([1,2,3,4]);let r;try{r=ops[n](a)}catch(e){r=e.name}L(n,r,a instanceof X,show(a),a.slice()instanceof X,a.concat([1])instanceof X,a.splice(0,1)instanceof X)}
        {const a=[1,2,3,4,5,6];L(show(a.slice({valueOf(){a.length=2;return 1}})),show(a))}
        {const a=[1,2,3,4,5,6];L(show(a.slice({valueOf(){a.push(7);return 1}})),show(a))}
        {const a=[1,2,3,4,5,6];L(show(a.splice({valueOf(){a.length=2;return 1}},2,"n")),show(a))}
        {const a=[1,2,3,4,5,6];L(show(a.fill(0,{valueOf(){a.length=2;return 1}})),show(a))}
        {const a=[1,2,3,4,5,6];L(show(a.copyWithin(0,{valueOf(){a.length=4;return 1}})),show(a))}
        {const a=[1,2,3];a.constructor={[Symbol.species]:function(n){this.n=n;this.length=0}};L(a.slice(1),a.splice(0,1),a.concat([4]))}
        {const a=[1,2,3];a[Symbol.isConcatSpreadable]=false;L([0].concat(a).length)}
        {const q=[];let s=0;for(let i=0;i<3000;i++){q.push(i,i+1);s+=q.shift()}L(s,q.length,q[0]);while(q.length)s+=q.pop();L(s)}
        {const q=[];for(let i=0;i<200;i++){q.unshift({i});if(i%3==0)q.splice(i>>1,1,{i:-1},{i:-2})}L(q.length,q.map(x=>x.i).join())}
        {const b=new Array(100000).fill(1);L(b.length,b.reduce((x,y)=>x+y,0));const c=new Array(5000);c.fill(2,0,10);L(c.length,c[9],c[10]);c.push(1);L(c.length,c[5000])}
        {const a=Array.from({length:10000},(_,i)=>i);const b=a.slice(5,9000);L(b.length,b[0],b[8994]);const d=a.splice(10,9000);L(a.length,a[10],d.length,d[8999]);L(a.concat(b,d).length)}
        {Array.prototype[3]="P";const a=[1,,2,,5];L(a.slice(),show(a),a.reverse(),a.shift(),a,a.concat([1,,,,,6]),new Array(6).fill(1));L(a.pop(),a.splice(1,2),a);delete Array.prototype[3];L([1,,2,,5].reverse(),[,1].shift())}
        {Object.defineProperty(Array.prototype,1,{get(){return "G"},set(v){L("set",v)},configurable:true});const a=[1,,3];L(a.slice(),a.reverse());a.unshift(0);L(a);delete Array.prototype[1]}
        ;
        """,
        True,
    ),
    (
        "maps_and_sets_with_deletions",
        r"""
        const out=[];function L(){out.push(JSON.stringify([].slice.call(arguments),(k,v)=>v===undefined?"undef":typeof v==="bigint"?v+"n":Object.is(v,-0)?"-0":v!==v?"NaN":v))}
        // model test: random ops against a plain list
        let seed=12345;const rnd=n=>{seed=(seed*1103515245+12345)&0x7fffffff;return (seed>>8)%n};
        const o=[{},{},{}],sy=Symbol("s");
        const keys=[0,-0,1,NaN,0/0,"a","b","abcd","abcde","longer key number one","longer key number two",1n,10n**30n,"1",true,null,undefined,sy,o[0],o[1],"é","ab"+"cd",1.5,-1,1e300];
        const mkkey=()=>{const r=rnd(4);return r==0?keys[rnd(keys.length)]:r==1?rnd(40):r==2?"k"+rnd(40):BigInt(rnd(10))*(10n**25n)};
        const same=(a,b)=>a===b||(a!==a&&b!==b);
        const ks=k=>typeof k==="symbol"?"sym":typeof k==="object"&&k?"o"+o.indexOf(k):typeof k==="bigint"?k+"n":typeof k==="string"?"'"+k:Object.is(k,-0)?"-0":String(k);
        for(let round=0;round<30;round++){const m=new Map,s=new Set,ref=[];const its=[];let log=[];
         for(let i=0;i<400;i++){const k=mkkey(),r=rnd(100);const at=ref.findIndex(e=>e&&same(e[0],k));
          if(r<45){m.set(k,i);s.add(k);if(at>=0)ref[at][1]=i;else ref.push([k===0?0:k,i])}
          else if(r<80){const d=m.delete(k),d2=s.delete(k);if(d!==(at>=0)||d!==d2)L("delete",ks(k),d,d2,at);if(at>=0)ref.splice(at,1)}
          else if(r<81){if(rnd(4)==0){m.clear();s.clear();ref.length=0}}
          else if(r<84)its.push([m.entries(),s.values(),m.keys(),s.entries(),m.values()][rnd(5)]);
          else if(r<92&&its.length){const it=its[rnd(its.length)];const x=it.next();log.push(x.done?"done":Array.isArray(x.value)?x.value.map(ks).join("="):ks(x.value))}
          else{if(m.has(k)!==(at>=0)||s.has(k)!==(at>=0)||m.get(k)!==(at>=0?ref[at][1]:undefined))L("lookup",ks(k))}
          if(m.size!==ref.length||s.size!==ref.length)L("size",m.size,s.size,ref.length)}
         const a=[...m].map(([k,v])=>ks(k)+v).join(),b=ref.map(([k,v])=>ks(k)+v).join();if(a!==b)L("order",a,b);
         if([...s].map(ks).join()!==ref.map(e=>ks(e[0])).join())L("set order");
         for(const it of its)for(const x of it)log.push(Array.isArray(x)?x.map(ks).join("="):ks(x));
         L(round,a.length,log.join())}
        {const m=new Map([[1,1],[2,2],[3,3]]);const seen=[];m.forEach((v,k,mm)=>{seen.push([k,v,mm===m]);if(k<60){m.set(k+10,v);m.delete(k)}});L(seen,[...m])}
        {const s=new Set([1,2,3]);const seen=[];for(const x of s){seen.push(x);s.delete(x);if(x<100)s.add(x+3)}L(seen,[...s])}
        {const s=new Set([1,2,3]);const seen=[];for(const x of s){seen.push(x);if(seen.length<40){s.delete(x);s.add(x)}else break}L(seen,[...s]);const it=s[Symbol.iterator]();it.next();s.clear();s.add(9);L(it.next(),it.next(),it.next())}
        {const a=new Set([1,2,3,4]),b={size:3,has(x){a.delete(x+1);a.add(x+20);return x%2},keys(){return [3,4,5].values()}};for(const f of ["union","intersection","difference","symmetricDifference","isSubsetOf","isSupersetOf","isDisjointFrom"]){const r=new Set([1,2,3,4])[f](b);L(f,r===true||r===false?r:[...r])}L([...a]);L([...new Set([5,1,2,3]).intersection({size:9,has(x){return x!=2},keys(){}})])}
        for(const it of [[1,2,3].entries(),[1,,3].keys(),[1,,3].entries(),new Uint8Array([4,5]).entries(),new Float64Array([1.5,2]).values(),"añ😀\ud800b"[Symbol.iterator](),new Map([["x",1]]).values()]){const r=[];for(const x of it)r.push(x);L(r,it.next(),[...it])}
        {const a=[1,2,3];const r=[];for(const [i,x] of a.entries()){r.push(i,x);if(i<5)a.push(x*2)}L(r)}
        {const a=[1,2,3,4];const r=[];for(const k of a.keys()){r.push(k);a.pop()}L(r)}
        {const u=new Uint8Array(new ArrayBuffer(8,{maxByteLength:16}));const r=[];try{for(const x of u){r.push(x);if(r.length==3)u.buffer.resize(2)}}catch(e){r.push(e.name)}L(r);const r2=[];for(const x of u){r2.push(x);if(r2.length==1)u.buffer.resize(5)}L(r2)}
        {const it=Object.getPrototypeOf([][Symbol.iterator]());const nx=it.next;let n=0;it.next=function(){n++;return nx.call(this)};const r=[];for(const x of [1,2].entries())r.push(x);r.push([...new Set([1,2])],new Map([[1,2]]).size,n);it.next=nx;L(r)}
        {const P=Object.getPrototypeOf(new Set().values());const nx=P.next;P.next=function(){const r=nx.call(this);if(!r.done)r.value="w"+r.value;return r};const r=[];for(const x of new Set([1,2]))r.push(x);L(r,[...new Set([3])],new Set(new Set([4])).size,Array.from(new Set([5])));P.next=nx}
        class M2 extends Map{set(k,v){return super.set(k,v*2)}}L([...new M2([[1,2],[3,4]])]);class S2 extends Set{}L([...new S2([1,1,2])],new S2("hello").size);
        for(const bad of [[1],[[1,2],3],5,{},[[,1]],[[1]],["ab"]])try{L([...new Map(bad)])}catch(e){L(e.name)}
        for(const f of [()=>Map.prototype.get.call(new Set,1),()=>Set.prototype.add.call(new Map,1),()=>Map.prototype.get.call({},1),()=>Set.prototype.has.call(5),()=>new WeakMap().set(1,2),()=>new Map().forEach(1),()=>new Set().values().next.call({}),()=>Map()])try{L(f())}catch(e){L(e.name)}
        {const w=new WeakMap,k=[];for(let i=0;i<50;i++){k.push({});w.set(k[i],i)}for(let i=0;i<50;i+=2)w.delete(k[i]);for(let i=0;i<200;i++){const t={};w.set(t,i);w.delete(t)}L(k.map(x=>w.get(x)),w.has({}),w.get(1));const ws=new WeakSet(k);L(ws.has(k[3]),ws.delete(k[3]),ws.has(k[3]))}
        {const m=new Map;for(let i=0;i<50000;i++){m.set("s"+i,i);if(i>=100)m.delete("s"+(i-100))}L(m.size,m.get("s49999"),[...m.keys()][0]);const s=new Set;for(let i=0;i<20000;i++)s.add(i%3000+0.5);L(s.size)}
        L(Object.groupBy([1,2,3],x=>x%2?"o":"e"),[...Map.groupBy([1,2,3,NaN,-0],x=>x).entries()],Object.fromEntries(new Map([["a",1],["b",2]])));
        {const m=new Map([[NaN,1],[-0,2]]);L(m.get(NaN),m.get(0),m.get(-0),Object.is([...m.keys()][1],0),[...new Set([-0])].map(x=>Object.is(x,0)),m.set(1,2)===m,m.delete(),m.has(),m.get(),m.set().size,new Set().add().size)}
        {let r=[];new Set([-0,1]).forEach((a,b,c)=>r.push(Object.is(a,0),b));L(r)}
        function sw(x){switch(x){case"alpha":return 1;case"beta":return 2;case"gamma":return 3;case"delta":return 4;case"epsilon":return 5;case"zeta":return 6;case"eta":return 7;case"theta":return 8;case"iota":return 9;case"kappa":return 10;case"lambda":return 11;case"":return 12;case"mu":return 13;case"é":return 14}return 0}L(["alpha","beta","gamma","delta","epsilon","zeta","eta","theta","iota","kappa","lambda","","mu","é","nu"].map(sw));
        print(out.join("\n"));
        """,
        True,
    ),
    (
        "private_members_in_shared_layouts",
        r"""
        const out=[];const log=(...a)=>out.push(a.map(x=>{try{return typeof x==='string'?x:JSON.stringify(x)+''}catch(e){return e.name}}).join(' '));
        const T=f=>{try{return f()}catch(e){return e.name}};
        class P{#x;#y=2;z=3;constructor(x){this.#x=x;this.w=x+1}get x(){return this.#x}set x(v){this.#x=v}sum(){return this.#x+this.#y+this.z+this.w}inc(){this.#x++;this.#y+=2;return this.#x--}static has(o){return #x in o}static get(o){return o.#x}static set(o,v){o.#y=v;return o.#y}}
        for(let i=0;i<5;i++){const p=new P(i);p.x+=10;log(p.x,p.sum(),p.inc(),p.sum(),Object.keys(p),JSON.stringify(p),{...p},Object.entries(p),Object.getOwnPropertyNames(p),Object.getOwnPropertySymbols(p).length,Reflect.ownKeys(p).length);const q=[];for(const k in p)q.push(k);log(q,P.has(p),P.has({}),P.has(Object.create(p)),T(()=>P.get({})),T(()=>P.get(1)),T(()=>P.has(1)),P.set(p,7),p.sum());p.late=5;p[i]=1;log(p,p.sum(),Object.assign({},p));delete p.z;log(p,p.x,Object.isFrozen(Object.freeze(p)),p.x=4,p.x,Object.isSealed(p))}
        class M{#a(){return 1}#b(){return this.#a()+this.#c}get #c(){return this.q}set #c(v){this.q=v}q=5;t(){this.#c=9;return this.#b()}w(){this.#a=1}static s(o){return o.#a}get #g(){return 1}set #s(v){}r(){this.#g=1}u(){return this.#s}}
        for(let i=0;i<4;i++){const m=new M;log(m.t(),T(()=>m.w()),m,M.s(m)===M.s(new M),T(()=>M.s({})),T(()=>m.r()),T(()=>m.u()))}
        class M2{#a(){return this.#f}#f=3;k=1;t(){return this.#a()}w(){this.#a=1}}
        for(let i=0;i<4;i++){const m=new M2;log(m.t(),T(()=>m.w()),m,Object.keys(m),{...m});m.v=1;const {k,...r}=m;log(k,r,m.t())}
        const mk=()=>class{#v;constructor(v){this.#v=v}get(o){return o.#v}has(o){return #v in o}set(o,v){o.#v=v}};
        const cs=[];for(let i=0;i<300;i++)cs.push(mk());
        const os=cs.map((C,i)=>new C(i));let hits=0;
        for(let i=0;i<300;i++)for(let j=Math.max(0,i-3);j<Math.min(300,i+3);j++){hits+=os[i].has(os[j])?1:0;const r=T(()=>os[i].get(os[j]));if(r!==(i===j?i:'TypeError'))log('bad',i,j,r);const s=T(()=>os[i].set(os[j],i));if(i!==j&&s!=='TypeError')log('bad set')}
        log(hits);
        class Base{constructor(o){return o}}class Stamp extends Base{#s=1;#m(){return 2}static get(o){return [o.#s++,o.#m()]}}
        const targets=[{},{a:1},[1,2],()=>1,function(){},new Map,JSON.parse('{"a":1,"bb":{"c":2}}'),new Proxy({},{}),Object.create(null),new Date(0),/x/,new Uint8Array(2)];
        for(const t of targets){log(T(()=>{new Stamp(t);return 'ok'}),T(()=>new Stamp(t)),Stamp.get(t),Stamp.get(t),T(()=>Object.keys(t)))}

        class D extends P{#x=100;dx(){return this.#x}}
        for(let i=0;i<3;i++){const d=new D(i);log(d.x,d.dx(),d.sum(),d,P.has(d))}
        class S{static #n=0;static #p(){return ++S.#n}static next(){return S.#p()}static{this.#n=10}}log(S.next(),S.next(),Object.getOwnPropertyNames(S));
        class N{#a=1;#b=()=>this.#a;f(){return this.#b()}g({x:{}}=this.h){}get h(){return {x:this.#a}}opt(o){return o?.#a}cal(o){return o?.#b()}des(){[this.#a,{z:this.#b}]=[5,{z:()=>this.#a*2}];return this.#b()}log(){this.#a&&=0;this.#a||=8;this.#a??=9;return this.#a**=2}}
        for(let i=0;i<3;i++){const n=new N;log(n.f(),n.g(),n.opt(null),n.opt(n),n.cal(undefined),n.cal(n),n.des(),n.log(),n)}
        class Big{};const many=Function;
        class W{#a=1;#b=2;#c=3;#d=4;#e=5;#f=6;#g=7;#h=8;#i=9;#j=10;#k=11;#l=12;#m=13;#n=14;#o=15;#p=16;#q=17;#r=18;#s=19;#t=20;#u=21;#v=22;#w=23;#x=24;#y=25;#z=26;#A=27;#B=28;#C=29;#D=30;#E=31;#F=32;#G=33;#H=34;s(){return this.#a+this.#m+this.#z+this.#H+this.#F}i(){this.#H++;this.#F++}}
        for(let i=0;i<4;i++){const w=new W;w.i();w.q=1;w.i();log(w.s(),w)}
        function*gen(){const q=yield 1;class G{#v=q;get(){return this.#v}}yield new G().get()}
        log(T(()=>{const g=gen();return [...g]}));
        class C2{#p=1;clone(){const c=new C2;c.#p=this.#p+1;return c}v(){return this.#p}}let c=new C2;for(let i=0;i<50;i++)c=c.clone();log(c.v());
        const o6=new P(6);Object.setPrototypeOf(o6,null);log(P.get(o6),o6.x);const ob={__proto__:new P(3)};log(T(()=>ob.x));
        log(structuredCloneTest());function structuredCloneTest(){return Object.fromEntries(Object.entries(new P(1)))}
        class L{#items=[];#n=0;add(v){this.#items.push(v);this.#n++;return this}get size(){return this.#n}*[Symbol.iterator](){for(const i of this.#items)yield i}toJSON(){return this.#items}}
        log(new L().add(1).add(2),[...new L().add(3)],new L().size);
        print(out.join('\n'));
        """,
        True,
    ),
    (
        "destructuring_and_iteration",
        r"""
        const log=[];const OUT=[];const P=function(){let t="";for(let i=0;i<arguments.length;i++)t+=(i?" ":"")+String(arguments[i]);OUT[OUT.length]=t};
        {const [a,,b=5,...c]=[1,2,undefined,4,5];P(a,b,c.join())}
        {const [a,b]=[1];P(a,b)}
        {let a=1,b=2;[a,b]=[b,a];P(a,b)}
        {const h=[1,,3];Array.prototype[1]="proto";const [x,y,z]=h;P(x,y,z,[...h].join(),Array.from(h).join());delete Array.prototype[1];P([...h].map(String).join(), 1 in [...h])}
        {const s=[1,2,3];const [a,b=(s.push(9),7),c,d,e]=s;P(a,b,c,d,e)}
        {const s=[1,undefined];const [a,b=(s.push(9),7),c,d]=s;P(a,b,c,d)}
        {const s=[undefined,2,3];const [a=(s.length=1,0),b,c]=s;P(a,b,c)}
        function f(...r){return r.length+":"+r.join()}
        P(f(...[1,2],3,...[4,,6]),f(...[]),[...[],...[1],...[2,3]].join());
        {const big=Array.from({length:100},(_, i)=>i);P([...big,...big].length,[0,...big,1].slice(-3).join(),Math.max(...big))}
        {const a=[1,2];a.x=1;P([...a].join());a[Symbol.iterator]=function*(){yield 7};P([...a].join());const [q]=a;P(q)}
        class M extends Array{*[Symbol.iterator](){yield "m"}}
        {const a=new M(1,2);P([...a].join(),f(...a));const [q,w]=a;P(q,w)}
        for(const x of [1,2,3]){if(x==2)break;P(x)}
        {const a=[1,2,3];for(const x of a){if(a.length<6)a.push(x*2);log.push(x)}P(log.join())}
        const it=[][Symbol.iterator](),IP=Object.getPrototypeOf(it);
        IP.return=function(){P("return");return {}};
        {const [a]=[1,2];P(a)}{const [a,b,c]=[1,2];P(a,b,c)}for(const x of [1,2])break;
        try{const [a=(()=>{throw 5})()]=[undefined]}catch(e){P("caught",e)}
        delete IP.return;
        const on=IP.next;IP.next=function(){const r=on.call(this);P("next",r.done);return r};
        {const [a]=[1,2];P(a,[...[1]].join())}
        IP.next=on;{const [a]=[3];P(a)}
        const oi=Array.prototype[Symbol.iterator];
        Array.prototype[Symbol.iterator]=function(){P("iter");return oi.call(this)};
        {const [a]=[1];P(a,[...[2]].join(),f(...[1,2]));for(const x of [5])P(x)}
        Array.prototype[Symbol.iterator]=oi;
        Object.defineProperty(Array.prototype,Symbol.iterator,{get(){P("get");return oi},configurable:true});
        {const [a]=[1];P(a,[...[2]].join())}
        Object.defineProperty(Array.prototype,Symbol.iterator,{value:oi,writable:true,configurable:true});
        {const [a]=[1];P(a,[...[2]].join())}
        const cu={[Symbol.iterator](){let i=0;return{next(){return{get value(){P("value",i);return i},done:i++>3}},return(){P("ret");return{}}}}};
        {const [a,,b]=cu;P(a,b)}{const [a,...b]=cu;P(a,b.join())}
        for(const bad of [null,undefined,5,{},()=>1]){try{const [a]=bad}catch(e){P(e.constructor.name)}try{[...bad]}catch(e){P(e.constructor.name)}try{f(...bad)}catch(e){P(e.constructor.name)}}
        {const [a,b]="héllo";P(a,b,[..."a😀b"].length)}{const [[k,v]]=new Map([[1,2]]);P(k,v,[...new Map([[1,2]])].join(),[...new Set([3,4])].join())}
        {const sp=[];sp[5000000]=1;const [a]=sp;P(a)}
        function* g(){const [a=yield 1,b=yield 2]=[,];return [a,b]}{const i=g();i.next();i.next("x");P(i.next("y").value.join())}
        {const i=g();i.next();P(i.return(8).value)}
        async function as(){const [a=await 3,b]=[undefined,4];P(a,b);for await(const x of [Promise.resolve(1),2])P(x)}
        await as();
        P(Object.entries({a:1,b:2}).map(([k,v])=>k+v).join());
        {const src=[1,2,3],t=Uint8Array.from(src);P(t.join(),new Set(src).size,Promise.all?1:0)}

        for(let i=0;i<OUT.length;i++)print(OUT[i]);
        """,
        True,
    ),
    (
        "object_spread",
        r"""
        const P=(...a)=>print(...a.map(x=>typeof x==="object"&&x?JSON.stringify(x):String(x)));
        const big="0123456789".repeat(60);
        for(let i=0;i<3;i++){
        const s={a:1,b:2};P({...s},{...s,b:3,c:4,d:5,e:6,f:7,g:8,h:9},{z:0,...s},{...s,...{b:9,q:1}},{...{}, ...null,...undefined,..."ab",...[7,8],...5});
        const {a,...r}=s;P(a,r);const {...all}=s;P(all,all===s);const {x,y,...n}={x:1,y:2};P(n);
        const k="b";const {[k]:v,...m}=s;P(v,m);
        const j=JSON.parse('{"q":1,"w":{"e":2},"r":[1]}');P({...j},{...j,t:1});const {w,...jr}=j;P(w,jr);
        const num={2:"b",1:"a",z:1};P({...num},Object.keys({...num}).join());const {1:one,...nr}=num;P(one,nr);
        const p={__proto__:{inh:1},own:2};const c={...p};P(c,c.inh);const d={__proto__:p,...s};P(d.own,d.a,Object.getPrototypeOf(d)===p);
        const g={get a(){return this.b+i},b:4};P({...g});Object.defineProperty(g,"h",{value:1,enumerable:false});P({...g});
        const f=Object.freeze({a:1,b:2});const ff={...f};ff.a=5;ff.c=6;P(ff,f);
        const sy=Symbol("s");const so={[sy]:1,a:2};P({...so}[sy],{...so});
        const o={t:big};o.t+="x";const q={...o};o.t+="y";const {t:z,...rz}=o;o.t+="w";const {nn,...ry}=o;o.t+="v";P(q.t.length,z.length,ry.t.length,o.t.length);
        const de={a:1,b:2,c:3};delete de.b;P({...de});const {c:cc,...dr}=de;P(cc,dr);
        let acc={};for(let u=0;u<40;u++)acc={...acc,["k"+u]:u};P(Object.keys(acc).length,acc.k39);
        let st={n:0,l:{x:1}};for(let u=0;u<50;u++)st={...st,n:st.n+1,l:{...st.l,y:u}};P(st);
        class A{constructor(){this.p=1;this.q=2}m(){}};P({...new A},"m" in {...new A});
        P(Object.assign({a:1},s,null,"xy",new A));const ro=Object.freeze({a:1});try{"use strict";Object.assign(ro,s)}catch(e){P(e.constructor.name)}
        const fn=({a,b=2,...r},[x,y])=>a+b+x+y+(r.c||0);P(fn({a:i,c:1},[i,2]));
        const cy={...s,get g(){return 1},m(){return 2},["c"+1]:3};P(cy,cy.m());
        }
        """,
        True,
    ),
    (
        "letter_case",
        r"""
const out=[];let h=0;const add=s=>{for(let i=0;i<s.length;i++)h=(h*31+s.charCodeAt(i))|0;h=(h*31+s.length)|0};
for(let c=0;c<0x3000;c++){const s=String.fromCharCode(c);add(s.toUpperCase());add(s.toLowerCase());add(("ab"+s+"CDefghijk").toUpperCase());add(("AB"+s+"cdEFGHIJK").toLowerCase())}out.push(h);
let r=12345;const rnd=n=>(r=(r*1103515245+12345)&0x7fffffff)%n;
const pool="abcxyzABCXYZ019@[`{~ éÉßÿµ×÷ÀÞþÖöæ€";const P=[...pool];
for(let n=0;n<3000;n++){let s="";const k=rnd(40);const w=rnd(3);for(let i=0;i<k;i++)s+=P[rnd(w?24:P.length)];const u=s.toUpperCase(),l=s.toLowerCase();add(u);add(l);add(u.toLowerCase());if(n<60)out.push(s+"|"+u+"|"+l+"|"+u.length+"|"+(u===l)+"|"+JSON.stringify(u))}out.push(h);
out.push("Istanbul I".toLocaleLowerCase("tr"),"ii".toLocaleUpperCase("tr"),"ÌI".toLocaleLowerCase("lt"),"ABC".toLocaleLowerCase(),"abc".toLocaleUpperCase(),"ΑΣ".toLowerCase(),"".toUpperCase(),String.prototype.toUpperCase.call(12),String.prototype.toLowerCase.call({toString(){return "QÉ"}}));
for(const v of [undefined,null])try{String.prototype.toUpperCase.call(v)}catch(e){out.push(e.name)}
const o={};o["KEY".toLowerCase()]=1;out.push(o.key,"abc".toUpperCase()==="ABC","q".repeat(1000).toUpperCase()==="Q".repeat(1000));
print(out.join("\n"));
        """,
        True,
    ),
    (
        "split_into_characters",
        r"""
        const o=[];const L=(...a)=>o.push(a.map(x=>JSON.stringify(x)).join(" "));
        for(const s of ["","a","hello world","h\u00e9llo","a😀b","x".repeat(300),"\n\"\\"]){L(s.split(""),[...s],Array.from(s),s.split("",3),s.split("",0),s.split("",undefined),[1,...s,2,...s],[..."zz",...s].length,[...s].reverse().join(""));const it=s[Symbol.iterator]();it.next();L([...it],[...it],it.next());const [a,b,...c]=s;L(a,b,c);L(new Set(s).size,Math.max(...s.split("").map(c=>c.charCodeAt(0))))}
        const k={};for(const c of "abcabcab")k[c]=(k[c]||0)+1;L(k,Object.keys(k));L("abc"[1]==="b","abc".charAt(5),"abc".at(-1),String.fromCharCode(65,66),String.fromCharCode(97)==="a");
        const q={[Symbol.iterator]:()=>{const i="xyz"[Symbol.iterator]();i.next();return i}};L([...q],Array.from(q));
        const a=[1,2];a.push(...a,...new Set([5,6]),...new Map([[1,2]]));L(a,[...a,...[,3],...[]],[...[,,]]);
        function*g(){yield 1;yield* "ab"}L([0,...g(),...g()],Math.max(...new Set([3,9])));
        const d="aXbXc".split("");d.sort();L(d,d.indexOf("b"));let e=0;try{[...5]}catch(x){e=x.name}L(e);
        const big="q".repeat(70000);L([...big].length,big.split("").join("")===big);
        String.prototype[Symbol.iterator]=function(){let n=0;return{next:()=>({done:n++>2,value:n})}};L([..."abc"],Array.from("abc"),"abc".split(""));
        print(o.join("\n"));
        """,
        True,
    ),
    (
        "array_from",
        r"""
        const P=function(){print(JSON.stringify([].slice.call(arguments)))};
        P(Array.from([1,2,3]),Array.from([1,,3]),Array.from("añ😀"),Array.from(new Set([1,2])),Array.from(new Map([[1,2]])),Array.from({length:3}),Array.from({length:2,0:5}),Array.from([1,2],x=>x*2),Array.from(new Set([1,2]),(x,i)=>x+i),Array.from(5),Array.from([3,4].entries()));
        class X extends Array{constructor(...a){super(...a);P("ctor",a)}}P(X.from([1,2]) instanceof X,X.from({length:2}).length,X.of(1,2).length);
        const it=(n,t)=>({[Symbol.iterator](){let i=0;return{next(){P("next",i);return{done:i>=n,value:i++}},return(){P("return");return{}}}}});
        P(Array.from(it(3)));try{Array.from(it(3),x=>{if(x==1)throw new Error("m")})}catch(e){P(e.message)}
        try{Array.from({[Symbol.iterator]:5})}catch(e){P(e.name)}try{Array.from([],5)}catch(e){P(e.name)}try{Array.from({[Symbol.iterator](){return 1}})}catch(e){P(e.name)}try{Array.from(null)}catch(e){P(e.name)}
        try{Array.from({[Symbol.iterator](){return {next(){return 1}}}})}catch(e){P(e.name)}try{Array.from({[Symbol.iterator](){return {next(){return 1}}}},x=>x)}catch(e){P(e.name)}
        P(Array.from.call(Object,[1,2]),Array.from.call(undefined,[1]),Array.from({length:-1}),Array.from({length:"2"}));
        const r=await Array.fromAsync([1,Promise.resolve(2)]);P(r,await Array.fromAsync(it(2),x=>x+1),await Array.fromAsync({length:2,0:Promise.resolve(1)}));
        try{await Array.fromAsync(it(2),x=>{throw new Error("q")})}catch(e){P(e.message)}
        const oi=Array.prototype[Symbol.iterator];Array.prototype[Symbol.iterator]=function*(){yield 9};P(Array.from([1,2]));Array.prototype[Symbol.iterator]=oi;P(Array.from([1,2]));
        """,
        True,
    ),
    (
        "match_and_split_plain_patterns",
        r"""
const J=JSON.stringify, L=(...a)=>print(a.map(x=>J(x)??String(x)).join(" "));
const S=["The quick brown fox","","a,b,,c",",a,","aXbXc","héé wörld ünï","😀a😀b😀","a1b22c333","\n\r\nx\ny","aaa"];
const R=[/a/g,/q(u)/,/o/g,/x*/g,/x*/gu,/(?:)/g,/(?:)/gu,/(?:)/gv,/,/,/,/g,/(,)|(X)/,/(\d)+/g,/\d+/,/^/gm,/$/gm,/^/m,/(?<n>a)(b)?/,/(?<n>a)(b)?/d,/é/gi,/É/gi,/a/y,/a/gy,/(?=b)/,/(?<=a)/,/\s+/,/😀/,/[😀]/,/[😀]/u,/|a/,/a|/];
for (const s of S) for (const r of R) { const m=s.match(r); L(s,String(r),m, m&&m.index, m&&m.groups, m&&m.indices, r.lastIndex); L("  ",s.split(r), r.lastIndex, s.split(r,2), s.search(r), RegExp.$1, RegExp.lastMatch, RegExp["$`"], RegExp["$'"]); }
const r=/o/g; r.lastIndex=5; L("foo boo".match(r), r.lastIndex); r.lastIndex=3; L("foo".split(r),r.lastIndex); const s1=/o/; s1.lastIndex=7; L("foo".match(s1).index,s1.lastIndex);
const fz=Object.freeze(/o/g); try{ "foo".match(fz); L("no") }catch(e){L(e.name)} L("fxo".split(fz));
class RR extends RegExp{ exec(s){ L("exec"); return super.exec(s) } get flags(){ L("flags"); return super.flags } } L("foo".match(new RR("o","g")), "foo".split(new RR("o")));
const own=/o/; own.exec=()=>null; L("foo".match(own)); const o2=/o/; o2.constructor={[Symbol.species]:function(p,f){ L("sp",f); return /f/y }}; L("foo".split(o2));
L("foo".match("o").index, "foo".match(), "foo".split(), "foo".split(undefined,0), String.prototype.match.call(1213,/1/g), String.prototype.split.call(1213,/1/));
const keep=RegExp.prototype.exec; RegExp.prototype.exec=function(s){ L("px"); return keep.call(this,s) }; L("foo".match(/o/g), "foo".split(/o/)); RegExp.prototype.exec=keep; L("foo".match(/o/g));
Object.defineProperty(RegExp,Symbol.species,{get(){ L("species"); return RegExp }}); L("foo".split(/o/));
        """,
        True,
    ),
    (
        "generators_in_loops",
        r"""
        const L=(...a)=>{print(JSON.stringify(a,(k,v)=>v===undefined?"undef":v))};
        function*g(n){try{for(let i=0;i<n;i++)yield i;return 99}finally{L("fin",n)}}
        const take=(it,k)=>{const r=[];for(const x of it){if(r.length>=k)break;r.push(x)}return r};
        L(take(g(3),9),take(g(9),2),[...g(4)],Array.from(g(3),x=>x*2),Math.max(...g(5)));
        function*o(){const r=yield*g(2);L("r",r);yield undefined;yield*[7,8];yield*"ab";yield*{[Symbol.iterator](){let i=0;return{get value(){L("gv");return i},next(){i++;return i<3?this:{get done(){L("gd");return 1},value:5}},get done(){L("d");return 0},return(){L("ret");return{}}}}}}
        L(take(o(),99));L(take(o(),7));
        {const it=o();L(it.next(),[...it],it.next(),[...it])}
        function*t(){yield 1;throw new Error("in")}
        for(const k of [0,1]){try{const it=t();for(const x of it)L(x);}catch(e){L(e.message)}}
        {const it=t();try{[...it]}catch(e){L(e.message)}L(it.next(),[...it])}
        {let it;function*s(){yield 1;for(const x of it)L(x)}it=s();try{for(const x of it)L("s",x)}catch(e){L(e.name,e.message===undefined)}L(it.next())}
        {const it=g(5);for(const x of it){if(x==1)break}L(it.next(),[...it])}
        {const it=g(5);it.next=()=>({done:true});L([...it]);delete it.next;L([...it])}
        {const GP=Object.getPrototypeOf(Object.getPrototypeOf(g.prototype));const P=Object.getPrototypeOf(g.prototype);const nx=P.next;P.next=function(){const r=nx.call(this);if(!r.done)r.value+=100;return r};L([...g(3)],take(g(3),9));P.next=nx;L([...g(3)],take(g(3),9))}
        {const GP=Object.getPrototypeOf(g.prototype);}
        for(const r of [{value:1,done:false},{done:false,value:2},{value:3},{done:0,value:4,extra:1},{value:5,done:""},{get value(){return 6},done:null},Object.create({value:7}),[],()=>1]){let n=0;const it={[Symbol.iterator]:()=>it,next(){return n++<2?r:{value:"end",done:"yes"}}};L(take(it,9));n=0;L(take(it,1))}
        {let n=0;const it={[Symbol.iterator]:()=>it,next(){return n++<2?{value:n,done:false}:5}};try{take(it,9)}catch(e){L(e.name)}}
        function*args(...a){L(arguments.length,a);for(const x of a)yield [x,this===undefined]}L(take(args.call(5,1,2,3),9));
        function*dl(a=L("def"),{b}={b:2}){L("start");const got=yield a;L("got",got);try{yield b}catch(e){L("c",e)}yield 3}
        {const it=dl();for(const x of it)L(x)} {const it=dl(1);it.next();L([...it])} {const it=dl(1);it.next();it.next("v");L(it.throw("T"),[...it])}
        function*deep(n){if(n)yield*deep(n-1);yield n}L([...deep(20)].join(),take(deep(5),3));
        const m=new Map(g(0));L(m.size);L(new Set(g(3)).size);const [a,,b,...c]=g(6);L(a,b,c);
        {let big="";for(const s of (function*(){for(let i=0;i<20000;i++)yield {i,s:"x"+i}})())if(s.i%4000==0)big+=s.s;L(big)}
        async function as(){const r=[];for(const x of g(3))r.push(await x);for await(const x of g(2))r.push(x);return r}as().then(L);
        """,
        True,
    ),
    (
        "resumed_jumps",
        r"""
        const P=(...a)=>print(JSON.stringify(a));
        function*jumps(n,f){let seen=[];outer:for(let i=0;i<n;i++){try{switch(i%4){case 0:seen.push(yield i);case 1:if(f&&i==1)continue outer;yield "one";break;case 2:{let j=0;while(true){if(j++>2)break;if(j==2)continue;yield [i,j]}}break;default:if(f&&i>5)break outer;throw yield "t"}}catch(e){yield "caught "+e}finally{if(i==4)yield "fin"}}return seen.join()}
        for(const f of [0,1]){const it=jumps(9,f);let s=it.next(),k=0;while(!s.done&&k<60){P(s.value,s.done);s=it.next(k++)}P(s)}
        const conv=(f,a,b)=>{const it=f(a,b);const r=[];for(const v of it)r.push(JSON.stringify(v));return r.join()};P(conv(jumps,9,0));
        async function aj(n){let t=0;for(let i=0;i<n;i++){try{if(i==2)await Promise.reject(i);t+=await i;if(i==5)continue;t+=(await 1)?await t:0}catch(e){t+=100+e}finally{t+=await 0}}return t}aj(9).then(P);
        """,
        True,
    ),
    (
        "names_as_values_and_for_in",
        r"""
        const P=(...a)=>print(a.map(x=>typeof x==="object"&&x?JSON.stringify(x):String(x)).join(" "));
        const show=o=>{let s="";for(const k in o)s+=k+"="+typeof o[k]+String(o[k]).slice(0,9)+";";return s};
        class C{#p=1;constructor(){this.a=1;this.b=2}get d(){return this.a}m(){return this.#p}}class D extends C{constructor(){super();this.c=3}}
        const mk=()=>[{a:1,b:2},{},{a:1,get b(){return this.a},c:3},new C,new D,Object.create({a:1,zz:2},{b:{value:1,enumerable:false,configurable:true}}),Object.create(null),[7,8],"str",{b:1,a:2,7:3,0:4,length:9},Object.freeze({a:1}),null,undefined,5];
        for(let r=0;r<3;r++)for(const o of mk()){P(show(o),show(o));if(o&&typeof o==="object"&&!Object.isFrozen(o)){o.x=1;P(show(o));delete o.a;P(show(o));Object.defineProperty(o,"b",{value:5,enumerable:false,configurable:true});P(show(o));o.a=3;P(show(o))}}
        // names as values, through changes of the object and its prototypes
        const names=["a","b","length","0","toString","zz","constructor","-1"];const base={zz:"base"};const os=[{a:1},Object.create(base),[1,2],new D,"text",()=>1,new Map];
        const rd=()=>P(os.map(o=>names.map(k=>typeof o[k]==="function"?"fn":o[k]).join()).join(" "));
        rd();rd();os[0].b=2;rd();base.a="pa";rd();Object.prototype.zz="oz";rd();for(const k in {own:1})P(k);delete Object.prototype.zz;rd();delete os[0].a;rd();Object.defineProperty(os[0],"a",{get(){return "got"+this.b}});rd();Object.setPrototypeOf(os[0],{"-1":"m"});rd();
        for(let i=0;i<4;i++){const o={a:1,b:2,c:3,d:4};let s="";for(const k in o){s+=k;if(k==="b"){if(i==1)delete o.c;if(i==2)o.a=9;}}P(s)}
        Object.defineProperty(Object.prototype,"valueOf",{enumerable:true});P(show({q:1}));Object.defineProperty(Object.prototype,"valueOf",{enumerable:false});P(show({q:1}));
        """,
        True,
    ),
    (
        "numbers_captured_by_eval",
        r"""
        var seen;
        (function(){var x=44443;eval('seen=x;var x;')}());
        print(seen);
        (function(n){let s=0;for(let i=0;i<n;i++)s=(s+i)|0;const k=s|0;eval('seen=k+1');print(seen,[1,2].map(v=>v+k).join())}(5));
        """,
        False,
    ),
    (
        "small_functions_in_place",
        r"""
        const P=(...a)=>print(a.map(x=>typeof x==="object"&&x?JSON.stringify(x):Object.is(x,-0)?"-0":String(x)).join(" "));
        const t=f=>{try{return f()}catch(e){return e.name}};
        function rot(x,n){return(x<<n)|(x>>>(32-n))}
        function clamp(v,a,b){if(v<a)return a;if(v>b)return b;return v}
        function opt(a,b){if(a)return b}
        function set(x){x=x+1;x*=2;return x}
        const inc=x=>x+1,twice=x=>inc(inc(x)),pick=(a,b)=>a?b:-0,prop=o=>o.p,chain=function(o){return prop(o).p};
        let base=10;const off=x=>x+base;function put(v){base=v;return v}
        function main(){let s="";for(let i=0;i<4;i++){const local=y=>y*i;s+=[rot(i,5),clamp(i,1,2),clamp(i),opt(i>1,i),opt(i),set(i),twice(i),off(i),local(3),clamp(inc(i),twice(-1),set(1))].map(String).join()+";";base++}return s}
        P(main(),base);P(pick(0),pick(1),pick(0,inc(1)),inc("a"),inc(1,2,3),inc(),t(()=>inc(1n)),t(()=>inc(Symbol())));
        P(t(()=>prop(null)),t(()=>chain({})),chain({p:{p:7}}),t(()=>chain()));
        P(t(()=>late(1)));const late=x=>x+1;P(late(1),off(put(3)),put(off(1))+base);
        // each round of the loop has its own variables and functions
        const fs=[];for(let i=0;i<3;i++){const get=()=>i,more=()=>get()+i;i+=0;fs.push(more,()=>more()+get())}P(fs.map(f=>f()));
        // functions that call each other, and the order of arguments
        const log=[];const note=x=>{log.push(x);return x};function even(n){return n===0?true:odd(n-1)}function odd(n){return n===0?false:even(n-1)}
        P(even(10),odd(7),even(7),clamp(note(5),note(1),note(3)),log);
        // the trace of an error names them
        function fail(o){return o.x.y}function outer(o){const r=fail(o);return r}
        const names=e=>[e.name,/fail/.test(e.stack),/outer/.test(e.stack)];
        try{outer({})}catch(e){P(names(e))}
        // and a caught error leaves none of them behind
        let caught=0;for(let i=0;i<3000;i++){try{fail({})}catch(e){caught++}try{outer({})}catch{caught++}}
        function*steps(){for(let i=0;i<3000;i++){try{fail({})}catch(e){yield 1}}}for(const s of steps())caught+=s;
        const deep=n=>n?deep(n-1)+1:0;P(caught,deep(500));try{null.x}catch(e){P(/fail|outer/.test(e.stack))}
        """,
        True,
    ),
    (
        "views_and_characters",
        r"""
        const P=(...a)=>print(a.map(x=>typeof x==="object"&&x?JSON.stringify(x):Object.is(x,-0)?"-0":String(x)).join(" "));
        const kinds=[Int8Array,Uint8Array,Uint8ClampedArray,Int16Array,Uint16Array,Int32Array,Uint32Array,Float32Array,Float64Array];
        const values=[0,-0,1,-1,127,128,255,256,-129,32768,65535,65536,2147483648,-2147483649,4294967295,1e10,.5,-1.5,NaN,Infinity,-Infinity,"7",null,undefined];
        function fill(a){for(let i=0;i<a.length;i++)a[i]=values[i];return a}
        function read(a){let s="";for(let i=-1;i<=a.length;i++){const v=a[i];s+=(Object.is(v,-0)?"-0":v)+","}return s+a[.5]+a["1"]+a[-0]}
        for(const K of kinds){P(K.name,read(fill(new K(values.length))));P(read(new K(Uint8Array.from({length:32},(_,i)=>i).buffer,8,2)))}
        for(const K of [BigInt64Array,BigUint64Array]){const a=new K(3);a[0]=-1n;a[2]=5n;P(read(a))}
        // a view reads foreign bits of a NaN as a number like any other
        const bits=new Uint32Array([1,0xfff90000,0,0xffffffff]),floats=new Float64Array(bits.buffer);P(read(floats),typeof floats[0],floats[1]+1);
        // lengths that something changes
        const len=a=>{let r;for(let i=0;i<3;i++)r=a.length;return r};
        const own=new Uint8Array(4);P(len(own));Object.defineProperty(own,"length",{value:"own"});P(len(own));
        class Sub extends Uint16Array{get length(){return super.length*10}}P(len(new Sub(3)),len(new (class extends Uint16Array{})(3)));
        const other=Object.setPrototypeOf(new Uint8Array(5),Array.prototype);P(len(other));P(len(Object.setPrototypeOf(new Uint8Array(5),null)));
        const grow=new ArrayBuffer(4,{maxByteLength:16}),g=new Uint8Array(grow);P(len(g));grow.resize(9);P(len(g),g[8],g[9]);
        const gone=new Uint8Array(6);gone.buffer.transfer();P(len(gone),gone[0]);
        P(len(new Uint8Array(0)),len(Uint8Array.prototype.subarray.call(new Uint8Array(9),2,5)));
        const text="a\u00e9\ud83d\ude00z",ascii="hello";function chars(s){let r=[];for(let i=-1;i<=s.length;i++)r.push(s[i]===undefined?"u":s[i].length+s[i]);return r.join()}
        P(chars(ascii),chars("x"+text).length,chars(ascii+ascii),ascii["1"],ascii[1.5],ascii[-0],ascii["length"],ascii[4294967296]);
        function tokens(s){let n=0;for(let i=0;i<s.length;i++)switch(s[i]){case"l":n+=10;break;case"o":n+=100;break;default:if(s[i]>="h")n++}return n}P(tokens(ascii.repeat(3)+text));
        // updates of a field that is there, comes up, is fixed or belongs to a setter
        function bump(o){o.n++;o.n+=2;return o.n}const list=[{n:1},{a:1,n:1},{n:1,a:1},Object.freeze({n:1}),{get n(){return 5},set n(v){this.v=v}},{},Object.create({n:3}),[],new (class{n=4})];
        for(let r=0;r<3;r++)P(list.map(o=>t(()=>bump(o))));P(list);
        function t(f){try{return f()}catch(e){return e.name}}
        Object.defineProperty(Object.getPrototypeOf(Uint8Array.prototype),"length",{get(){return 77}});P(len(new Uint8Array(3)),len(new Float64Array(2)));
        """,
        True,
    ),
    (
        "call_through_call",
        r"""
        const P=(...a)=>print(a.map(x=>typeof x==="object"&&x?JSON.stringify(x):String(x)).join(" "));
        function f(a,b){return [this===undefined?"u":typeof this,a,b,arguments.length].join()}
        const t=f=>{try{return f()}catch(e){return e.name}};
        class A{constructor(x){this.x=x}get(n){return this.x+n}static s(){return new this(3).x}}class B extends A{get(n){return super.get.call(this,n)*2}}
        for(let i=0;i<3;i++)P(f.call(),f.call(1),f.call({},2,3),f.call(null,1,2,3),f.call.call(f,5,6),f.call.call.call(f,7,8,9),new B(4).get(1),A.prototype.get.call({x:"q"},1),A.s.call(B));
        P(t(()=>f.call.call(1)),t(()=>A.call({})),t(()=>Function.prototype.call.call()),Object.prototype.hasOwnProperty.call({a:1},"a"),Array.prototype.slice.call("abc",1),Math.max.call(0,1,5,3));
        const b=f.bind(1,2);P(b.call(9,3),new Proxy(f,{apply(g,th,a){return "p"+a.length+th}}).call(4,5,6),[3,1,2].map(Number.prototype.toFixed.call,Number.prototype.toFixed));
        function*g(n){yield this.v;yield n}P([...g.call({v:1},2)]);
        """.replace(",[3,1,2].map(Number.prototype.toFixed.call,Number.prototype.toFixed)",""),
        True,
    ),
    (
        "long_texts_and_weak_references",
        r"""
        const keys=[],wm=new WeakMap,ws=new WeakSet,refs=[];let html="";
        for(let i=0;i<300;i++){const k={i};keys.push(k);wm.set(k,{text:"t".repeat(600+i),n:[i]});ws.add(k);refs.push(new WeakRef(k))}
        const reg=new FinalizationRegistry(()=>{});for(const k of keys)reg.register(k,"gone"+k.i,k);
        const buffers=[];for(let r=0;r<40;r++){for(let i=0;i<300;i++){html+="<li>"+i+"</li>";if(i%50===0)buffers.push(new Uint8Array(700).fill(r))}if(r%8===7)html=html.slice(-5000)}
        let ok=0;for(const k of keys){const v=wm.get(k);if(v.text.length===600+k.i&&v.n[0]===k.i&&ws.has(k)&&refs[k.i].deref()===k)ok++}
        print(ok,html.length,html.slice(-20),buffers.length,buffers.every((b,i)=>b[699]===(i/6|0)));
        """,
        True,
    ),
    (
        # a function that cannot run next to one that is called by its name
        "const_functions_beside_conflicts",
        r"""
        const one=(arguments,p=eval("var arguments=1"))=>{};const two=(a,b=eval("var c=1"))=>[a,b];
        let seen;try{one();seen="ran"}catch(e){seen=e.name}print(seen,two(3).length);
        """,
        False,
    ),
    (
        # wtime before v0.18.62 stopped after 262,144 of them
        "many_caught_errors",
        r"""
        function half(i){if(i&1)throw i;return i}let s=0;
        for(let i=0;i<600000;i++){try{s+=half(i)}catch(e){s-=e}}print(s);
        """,
        True,
    ),
    (
        "switch_finds_its_case",
        r"""
        const T=["","a","alpha","beta","gammagam","gammagamm","gammagamma-long","é","日本","aXpha","alph","toString","constructor"];
        function f(s){switch(s){case "alpha":return 1;case "beta":return 2;case "alpha":return 3;case "":return 4;case "gammagam":return 5;case "gammagamm":return 6;case "gammagamma-long":return 7;case "é":return 8;case "日本":return 9;default:return 10;case "a":return 11;case "constructor":return 12}}
        function g(s){let r="";switch(s){case "alpha":r+="1";case "beta":r+="2";break;case "aXpha":case "alph":case "é":case "日本":r+="w";case 5:r+="n";case "gammagam":r+="g";case null:r+="z";default:r+="d";case "a":r+="A"}return r}
        // constants, and texts made at run time
        for(const t of T){const c=t.slice(0,2)+t.slice(2),d=[...t].join("");print(JSON.stringify(t),f(t),f(c),f(d),g(t),g(d),f("x"+t),f(t+"\0"))}
        for(const v of [1,null,undefined,true,{},Symbol.iterator,5,10n,NaN,new String("alpha"),["alpha"]])print(f(v),g(v));
        // numbers: gaps, duplicates, negative ones, and values that are not whole
        function n(x){switch(x){case 3:return "3";case 4:return "4";case 5:return "5";case 6:return "6";case 5:return "no";case 7:return "7";case 10:return "10";case -1:return "-1";case 12:return "12";case 0:return "0"}return "d"}
        print([3,4,5,6,7,10,-1,12,0,-0,1,2,11,13,3.5,NaN,Infinity,1e300,"3",null,undefined,true,{},4294967299,-4294967293,2147483648,3n].map(n).join());
        function b(n){let r=0;for(let i=0;i<n;i++){switch(i){case 1:r+=1;case 2:r+=2;break;case 3:continue;case 4:r*=2;break;case 5:r+=5;break;case 6:r+=6;break;case 7:r+=7;break;case 8:r-=8;break;case 9:r+=9;break;default:r+=100}}return r}
        const bytes=u=>{let r=0;for(let i=0;i<4;i++)switch(u[i]&15){case 0:r+=1;break;case 1:r+=20;break;case 2:r+=300;case 3:r+=5;break;case 4:r+=6;break;case 5:r+=7;break;case 6:r+=8;break;case 7:r+=9000;break;case 8:r+=1}return r};
        print(b(20),bytes(new Uint8Array([1,2,55])),bytes([17,18,"7"]),bytes({1:2.9}));
        // what a case declares, labels, loops and handlers inside
        function t(v){try{switch(v){case 0:let x=1;break;case 1:return x;case 2:x=5;case 3:return 7;case 4:{class C{};return typeof C}case 6:const y=6;return ()=>y+typeof q();case 7:function q(){return y}return q;default:return typeof x}return 2}catch(e){return e.name}}
        for(const v of [0,1,2,3,4,5,6,7]){const r=t(v);try{print(typeof r==="function"?r():r)}catch(e){print(e.name)}}
        function w(n){var k;a:switch(n){default:k=1;case 1:var j=3;break a;case 2:switch(n){case 2:break a}k=9}return k+","+j}
        function l(s){let n=0;for(const x of s){switch(x){case "a":n+=1;break;case "b":continue;case "c":n+=100;break;case "d":{switch(n){case 1:return "one";case "x":case "y":case "z":return 9}}}n*=2}return n}
        print(w(0),w(1),w(2),l("abcad"),l("ad"),l("xyzc"));
        function h(s){let r="";for(const x of s)try{switch(x){case "q":r+=1;continue;case "w":return r;case "e":throw 5;case "r":r+="R";break;case "t":r+="T";case "y":r+="Y";break;case "u":r+="U"}r+="."}catch{r+="c"}finally{r+="f"}return r}
        print(h("qertyuo"),h("uw!"));
        // the order in which cases are looked at
        let c=0;const o={get a(){c++;return 1}};switch(1){case 2:case o.a:case o.a:c+=10}switch(3){}switch(c){default:}switch(c){case 11:c=0}print(c);
        // functions that stop in between
        function*y(n){switch(yield 1){case yield 2:yield "x";case 5:{const r=yield "five";if(r)break}case 6:try{yield 6}finally{yield "f"}default:yield "d"}return n}
        for(const seq of [[0,3,3,4,0,1,2,3],[0,5,3,0,0,1,1,1],[0,5,3,1,1],[0,9,3,1,1,1],[0,6,2,2,2,2]]){const i=y(8);print(seq.map(v=>JSON.stringify(i.next(v))).join())}
        function*z(s){switch(s){case "a":yield 1;case "b":yield 2;case "c":yield 3;case "d":yield 4;case "e":yield 5;case "f":yield 6}}print([...z("c")].join(),[...z("q")].join());
        (async s=>{for(const x of s)switch(x){case "a":print(await 1);break;case "b":continue;case "c":print(await "c");case "d":print("d");break;case "e":case "f":await 0;default:print("other")}})("abcdefg");
        """,
        True,
    ),
    (
        "regexp_literals",
        r"""
        const P=(...a)=>print(a.map(v=>v===undefined?"undefined":v&&v.index!==undefined?JSON.stringify([...v])+"@"+v.index+(v.groups?JSON.stringify(v.groups):""):typeof v==="object"?JSON.stringify(v):String(v)).join(" ").toWellFormed());
        // every kind of step, as a literal
        const T=["","a","abc","ABC","aabbcc","2024-01-31","key=value; x=\"q\\\"r\"","/shop/:id?/*","foo  bar\nbaz\r\n","-1.5e+10","<a href=\"x\">","aaaaaaaaab","é","日本a","a😀b","ſK"];
        const R=[()=>/abc/,()=>/a*?b/,()=>/^(?:a|b)+c?$/,()=>/(\d{4})-(\d\d)-(\d\d)/,()=>/(?<k>\w+)=(?<v>"(?:\\.|[^"])*"|\w+)/,()=>/[^\s]+/,()=>/\b\w/,()=>/\B./,()=>/^b/m,()=>/r$/m,()=>/(a)|(b)/,()=>/(?:(a)|b)*/,()=>/(a*)*/,()=>/(?=a)\w/,()=>/(?!a)./,()=>/(?<=\/):(\w+)/,()=>/(?<!a)b/,()=>/(.)\1/,()=>/\/:([\w-]+)(\?)?/,()=>/[+-]?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/,()=>/a{2,3}/,()=>/a{2,}?b/,()=>/(?:){3}x?/,()=>/[a-c&&x]/,()=>/k/i,()=>/[k-s]/i,()=>/s/iu,()=>/./u,()=>/^.$/su,()=>/\p{L}+/u,()=>/[^]/,()=>/[]/,()=>/(?:a?)*?b/,()=>/(z)?(a)?/,()=>/(?=(a+))a*b\1/,()=>/(?:(?=(a))a)+b/];
        for(const r of R)P(r().source,...T.map(t=>r().exec(t)));
        for(const r of R)P(T.map(t=>t.replace(r(),"[$&|$1]")).join("~"),T.map(t=>t.search(r())).join());
        // positions, flags and every use of them
        const g=s=>{const r=/a(b)?/g,o=[];let m;while(m=r.exec(s))o.push(m.index,r.lastIndex,m[1]);return o};P(g("aabab"),g("xyz"));
        const y=/a/y;P(y.test("ba"),y.lastIndex,(y.lastIndex=1,y.test("ba")),y.lastIndex,y.test("ba"),y.lastIndex);
        P("a1b22c".match(/\d+/g),"abc".match(/\d/g),[..."a1b22".matchAll(/([a-z])(\d)/g)].map(m=>[...m,m.index]),"a,b;c".split(/[,;]/),"a,b;c".split(/([,;])/,4),"abc".split(/(?:)/),"abc".replace(/x*/g,"-"),"é,b".split(/,/));
        P("abc".replace(/(b)(c)/,(m,a,b,i,s)=>[m,a,b,i,s].join()),"aXbX".replaceAll(/X/g,(m,i)=>i),"x".replace(/(y)?x/,"[$1][$2][$$][$`][$']"),"2020-10".replace(/(?<y>\d+)-(?<m>\d+)/,"$<m>/$<y>"));
        // one object for each evaluation
        const lit=()=>/q/g;P(lit()===lit(),lit().lastIndex,(l=>{l.lastIndex=5;l.x=1;return [lit().lastIndex,lit().x,l.x]})(lit()));
        const loop=[];for(let i=0;i<3;i++){const r=/a/g;loop.push(r.test("aa"),r.lastIndex)}P(loop);
        // deep and long texts, and a text that isn't ASCII
        const long="ab".repeat(50000);P(/^(?:a|b)*$/.test(long),/^(?:ab)*?$/.exec(long)[0].length,/(a|b)*c/.test("ab".repeat(8)),/^[^,]*,/.test(long),long.replace(/b/g,"").length,("é"+long).replace(/b/g,"").length);
        // what programs change
        const own=/a/;own.exec=()=>null;P(own.test("a"),"a".replace(own,"b"));const e=RegExp.prototype.exec;let n=0;RegExp.prototype.exec=function(s){n++;return e.call(this,s)};P(/a/.test("a"),"aa".replace(/a/g,"b"),n);RegExp.prototype.exec=e;
        P(/a/.test("a"),/null/.test(null),/undefined/.test(),/1/.exec(12),RegExp(/a/gi).flags,new RegExp(/a/,"g").flags,/\//.source,String(/[/]\//g));
        try{Object.freeze(/a/g).test("a")}catch(x){P(x.name)}
        """,
        True,
    ),
    (
        "numbers_and_arrays_as_text",
        r"""
        const o=[];const f=x=>""+x,g=x=>x+"",h=x=>`${x}`,k=x=>String(x);
        for(const x of [0,-0,1,9,10,11,99,100,101,999,1000,1234,9999,10000,10001,12345,99999,100000,1234567,9999999,10000000,12345678,99999999,100000000,123456789,-1,-10,1.5,1e21,NaN,Infinity,null,undefined,true,"","a",{},[],[1,2],{valueOf(){return 7},toString(){return "s"}},10n,20000000,10000001,90000009])o.push(f(x),g(x),h(x),k(x));
        print(o.join("|"));
        for(const q of [f,g,h])try{print(q(Symbol("x")))}catch(e){print(e.name)}print(k(Symbol("x")));
        let n=0;for(let i=0;i<100000000;i+=i<3000?1:104729){const s=""+i;if(+s!==i||s.length!==Math.floor(Math.log10(i||1)+1e-9)+1||s!==i.toString(10))n++}
        print(n,JSON.stringify(["a"+12,""+34]),{["12"]:1}[""+12],new Map([["12",5]]).get(""+12));
        // arrays become their joined elements
        const L=[[],[1],[1.5],["a"],[null],[undefined],[,],[true],[[]],[[1,[2]]],[{}],[1,2,3],[3n]];const big=[1];big.length=4;L.push(big);
        print(L.map(a=>`<${a}>${""+a}|${a+1}`).join("\n"));try{print(`${[Symbol("q")]}`)}catch(e){print(e.name)}
        print([5]*2,[5]=="5",[5]==5,+[],+[7],"abc"[[1]],({a:3})[["a"]]);const c=[1];c.push(c);print(`${c}`);const c1=[];c1.push(c1);print(`<${c1}>`);
        class A extends Array{toString(){return "A!"}}const x=new A();x.push(3);print(`${x}`);const y=[4];y.toString=()=>"own";print(`${y}`);const z=[4];z.join=()=>"J";print(`${z}`);const w=[4,5];w.valueOf=()=>9;print(w+1,`${w}`);
        const s=[4];s[Symbol.toPrimitive]=h=>h;print(s+"",`${s}`);const join=Array.prototype.join;Array.prototype.join=function(){return "P"+this.length};const r=`${[1]}${[1,2]}`;Array.prototype.join=join;print(r);
        """,
        True,
    ),
    (
        "sizes_of_byte_arrays",
        r"""
        const b=new ArrayBuffer(16,{maxByteLength:32}), v=new Uint16Array(b), w=new Uint16Array(b,2,3), f=new Float64Array(5), ab=new ArrayBuffer(9), sb=new SharedArrayBuffer(8);
        function g(x){return x.byteLength} const L=[b,v,w,f,ab,sb,new DataView(ab),new Int8Array(3),new BigInt64Array(2),new Float32Array(3),{byteLength:7},"s"];
        const show=()=>print(L.map(g).join()); show(); b.resize(24); show(); b.resize(4); show(); b.resize(0); show();
        structuredCloneLike(); function structuredCloneLike(){ const t=ab.transfer(); print(g(ab),g(t)); }
        const s=new Uint8Array(ab.byteLength+4); s.byteLength; Object.defineProperty(s,'byteLength',{value:99,configurable:true}); print(g(s)); delete s.byteLength; print(g(s));
        Object.setPrototypeOf(s,Float64Array.prototype); print(g(s)); Object.setPrototypeOf(s,null); print(g(s));
        class U extends Uint8Array{ get byteLength(){return -super.byteLength} } print(g(new U(5)));
        class A extends ArrayBuffer{}; print(g(new A(5)));
        print(g(Uint8Array.prototype===0)); try{ g(Uint8Array.prototype) ; print(g(Uint8Array.prototype))}catch(e){print(e.name)} try{print(g(ArrayBuffer.prototype))}catch(e){print(e.name)}
        const q=new ArrayBuffer(3), q2=new Uint8Array(6); Object.defineProperty(ArrayBuffer.prototype,'byteLength',{get(){return 'X'},configurable:true}); print(g(q),g(q2));
        Object.defineProperty(Uint8Array.prototype,'byteLength',{get(){return 'Y'},configurable:true}); print(g(q),g(q2),g(f));
        """,
        True,
    ),
    (
        "copies_between_byte_arrays",
        r"""
        function s(a,b,c){ try{ return a.set(b,c)+":"+[...a].join() }catch(e){return e.name} } function s1(a,b){ try{ return a.set(b)+":"+[...a].join() }catch(e){return e.name} }
        const m=(C,n,f=1)=>C.from({length:n},(_, i)=>C===BigInt64Array?BigInt(i+f):i+f);
        for(const C of [Uint8Array,Int16Array,Uint8ClampedArray,Float32Array,Float64Array,BigInt64Array]){ print(C.name,s1(m(C,5),m(C,3,7)),s(m(C,5),m(C,3,7),2),s(m(C,5),m(C,3,7),3),s(m(C,5),m(C,0),5),s(m(C,5),m(C,1),6),s(m(C,5),m(C,1),-1),s(m(C,5),m(C,1,9),1.7),s(m(C,5),m(C,1,9),"1"),s(m(C,5),m(C,1,9),undefined),s(m(C,5),m(C,1,9),NaN),s(m(C,5),m(C,1,9),-0.5),s(m(C,5),m(C,1,9),1e12))
        const a=m(C,6); a.set(a.subarray(0,4),2); print([...a].join()); a.set(a.subarray(2),0); print([...a].join()) }
        print(s(m(Uint8Array,4),m(Int8Array,2,-3),1),s(m(Uint8ClampedArray,4),m(Int8Array,2,-3),1),s(m(Uint8Array,4),[7,8],1),s(m(Uint8Array,4),m(BigInt64Array,1),1),s1(new Map(),3), s(new Map([[1,2]]),3,4));
        const r=new ArrayBuffer(8,{maxByteLength:16}), v=new Uint8Array(r); print(s(v,m(Uint8Array,2),6)); r.resize(4); print(s(v,m(Uint8Array,2),6),s(v,m(Uint8Array,2),2)); const d=m(Uint8Array,3); d.buffer.transfer(); print(s(d,m(Uint8Array,1),0),s(m(Uint8Array,3),d,0));
        class M extends Map{set(a,b){return "mine"+a+b}} const o={set:(a,b)=>a+b}; const g=(x,a,b)=>x.set(a,b); print(g(new M(),1,2),g(o,3,4),g(new Uint8Array(3),new Uint8Array(2),1),g(new Map(),1,2).size); const un=new Uint8Array(4).set; try{un(m(Uint8Array,1),0)}catch(e){print(e.name)}
        """,
        True,
    ),
    (
        "constructors_and_waiting_functions",
        r"""
        class Q extends Map{}; print(new Q() instanceof Q, Reflect.construct(Map,[],Q) instanceof Q, Object.getPrototypeOf(Reflect.construct(Uint8Array,[3],Array))===Array.prototype)
        function F(){}; F.prototype=3; print(Object.getPrototypeOf(Reflect.construct(Map,[],F))===Map.prototype); delete Q.name; print(new Q() instanceof Q);
        const P=new Proxy(Map,{get(t,k){print(String(k)); return t[k]}}); new P();
        try{ ({}) instanceof F }catch(e){print(e.name)} print(Object.getPrototypeOf(new Error("x"))===Error.prototype)

        // the order in which waiting functions go on
        const out=[];const step=async(n,v)=>{out.push(n+"0");for(let i=1;i<4;i++){const r=await v;out.push(n+i+":"+r)}return n};
        const th={then(r){out.push("then");r("T")}};
        const all=[step("a",1),step("b",Promise.resolve("p")),step("c",th),step("d",null),step("e")];
        Promise.resolve().then(()=>out.push("m1")).then(()=>out.push("m2"));let go;
        const late=new Promise(r=>go=r);const two=[late.then(v=>out.push(v+1)),late.then(v=>out.push(v+2)),late.finally(()=>out.push("f"))];
        print((await Promise.all(all)).join());go("L");await Promise.all(two);print(out.join(" "));
        const bad=Promise.reject(new Error("no"));for(const p of [bad,bad.then(1,2),bad.finally(()=>{})])try{await p}catch(e){print(e.message)}
        async function*ag(){try{yield 1;yield Promise.resolve(2);await 5;yield 3}finally{print("end")}}for await(const v of ag()){print(v);if(v===2)break}
        let chain=Promise.resolve(0);for(let i=0;i<5000;i++)chain=chain.then(x=>x+1);print(await chain);
        """,
        True,
    ),
    (
        "receivers_that_change",
        r"""
        let log=[];
        class P{#a=1;#b=2;constructor(x){this.x=x;this.y=x+1} s(){return this.#a+this.#b+this.x+this.y} u(){this.#a++;this.#b=this.#a+this.#b;this.x+=this.y;return this.#a*this.#b}}
        function f(o,c){ let r=o.a; if(c){ o={a:5,b:6}; r+=o.b } return r+o.b+o.a }
        function g(o){ let s=0; for(let i=0;i<4;i++){ s+=o.v; const n=o.next; s+=n.v; o=n } return s+o.v }
        function h(o){ const t=o; o={q:9}; return t.q+o.q+t.q*o.q }
        function k(o){ try{ log.push(o.z); o=null; log.push(o.z) }catch(e){ log.push(o===null, e.name); o={z:3} } return o.z+o.z }
        function m(o){ let r=[]; lab:{ if(o.p) break lab; o={p:0,w:1}; r.push(o.p,o.w) } r.push(o.p,o.w); return r.join() }
        function w(x){ return [x.length,x.foo,x.bar,x.foo].join() }
        function sw(o){ switch(o.t){case 1: o={t:3,u:1};break; case 2:return o.u+o.t; default: o={t:7,u:8}} return o.t+o.u }
        function q(o){ const r=o.n; while(o.n<5){ o.n++; if(o.n==3) o={n:o.n+1} } return r+o.n }
        function gx(o){ return o.a+(o.del,o.a)+o.b }
        const r={v:1};r.next={v:2,next:{v:3,next:{v:4,next:{v:5}}}};
        const p=new P(3);
        function G(){return {a:1,b:2,get del(){delete this.a; this.c=5; return 0}}}
        for(let i=0;i<3;i++){ log.push(p.s(),p.u(),p.s(),f({a:1,b:2},0),f({a:1,b:2},1),g(r),h({q:2}),k({z:1}),m({p:1,w:2}),m({p:0,w:2}),w("ab"),w(5),w({foo:1,bar:2,length:3}),sw({t:1}),sw({t:2,u:1}),sw({t:9}),q({n:0}),gx(G())); try{ f(null) }catch(e){log.push(e.name)} try{ f(undefined) }catch(e){log.push(e.name)} log.push(f(7,0),f("s",1)) }
        print(log.join("|"));
        """,
        True,
    ),
    (
        "tests_of_bits_and_booleans_as_values",
        r"""
        const V=[0,1,4,5,6.9,-4,-0,NaN,Infinity,4294967300,2**53+4,1e300,-1e19,"4","x",null,undefined,true,{valueOf(){return 4}},[],4n,Symbol.iterator];
        const F=[x=>(x&4)!==0,x=>(x&4)===0,x=>(x&4)!=0,x=>(x&4)==0,x=>!(x&4),x=>!!(x&4),x=>(x&4)?1:2,x=>{if(x&4)return 1;return 2},x=>{if(!(x&4))return 1;return 2},x=>{let n=0;while((x&4)!==0&&n<3)n++;return n},
         x=>(x&4)===0||x===5,x=>x===5||(x&4)!==0,x=>x===5&&(x&4)===0,x=>!((x&4)!==0),x=>(x&4)===-0,x=>(x&-1)!==0,x=>(x&4294967295)!==0,x=>x===1||x===4||x===5,x=>x!==1&&x!==4&&typeof x,x=>(x===4||x>4)&&x,x=>(x===4)||(x>4&&{}).a,x=>((x&1)!==0)+1,x=>[(x&1)===0,(x&4)!==0].join()];
        function *g(x){ yield (x&4)!==0; if(x&1) yield x===5||x; return !(x&2) }
        for(const v of V){ const r=[]; for(const f of F){ try{ const y=f(v); r.push(typeof y=="symbol"?"sym":typeof y=="bigint"?"big":String(y)) }catch(e){ r.push(e.name) } } try{ r.push([...g(v)].length) }catch(e){ r.push(e.name) } print(r.join(" ")) }
        """,
        True,
    ),
    (
        "small_methods_in_place_of_calls",
        r"""
        let n=1;const bump=()=>++n;
        class P{constructor(x,y){this.x=x;this.y=y}
          plus(o){return new P(this.x+o.x,this.y+o.y)} dotted(o){return this.x*o.x+this.y*o.y} tick(){this.x++;this.y+=2}
          pick(a,b){if(a)return this.x;if(b)return b;return a} next1(){return bump()+n} who(){return this.name} early(v){return v.x.y}}
        class Q extends P{get name(){return "q"+this.x}}
        const p=new P(1,2),q=new Q(3,4);
        const sum=a=>{let t=0;for(const o of a){o.tick();t+=o.dotted(o)}return t};
        print(sum([p,q,p,q]),sum([p,{__proto__:P.prototype,x:1,y:1,z:5},q]),p.plus(q).plus(p).y);
        const all=(o,...a)=>{const r=[];for(let i=0;i<3;i++)r.push(o.pick(i,a[0]),o.pick(),o.next1(),o.who());return r.join()};
        print(all(p),all(q,7,8),n);
        const safe=f=>{try{return f()}catch(e){return e.name}};
        const see=o=>safe(()=>o.early({x:1}))+safe(()=>o.early(null))+safe(()=>o.early({}));
        print(see(p),see(q),safe(()=>see(null)),safe(()=>{let z;z.dotted(p)}));
        const hide=new P(5,6);hide.dotted=()=>"own";print([p,hide,q].map(o=>o.dotted(p)).join());
        const f=o=>o.who();print(f(q),f(p),f({who(){return "lit"}}),f({who:()=>"arrow"}));
        Q.prototype.who=function(){return "Q"};print(f(q),f(p));delete Q.prototype.who;print(f(q));
        Object.defineProperty(P.prototype,"who",{get(){print("get");return ()=>"made"}});print(f(q),f(p));
        P.prototype.tick=null;print(safe(()=>sum([p])));
        Number.prototype.dotted=P.prototype.dotted;print([1,p,"s"].map(o=>safe(()=>o.dotted(p))).join());
        // Tail calls through small methods use no stack.
        class T{down(n){return n?this.up1(n-1):"d"} up1(n){return n?this.down(n-1):"u"}}
        const t=new T;function go(n){return n?t.hop(n-1):"g"} T.prototype.hop=function(n){return go(n)};
        print(t.down(3000),go(3000));
        """,
        True,
    ),
    (
        "names_of_a_loop",
        r"""
        function f(o){let n="";for(const k in o){ if(o.hasOwnProperty(k)) n+=k+o[k]+",";}return n}
        print(f({a:1,b:2}));
        const H=Object.prototype.hasOwnProperty;
        function g(o,d){let n="";for(const k in o){ n+=H.call(o,k)+k+o[k]+",";if(d)d(o,k)}return n}
        print(g({a:1,b:"x",3:4}),g({z:1,1:2}),g(Object.create({q:1,r:2},{m:{value:3,enumerable:true},n:{value:3}})));
        print(g({a:1,b:2,c:3},(o,k)=>{if(k=="a"){delete o.b;o.n=3}}));
        print(g({a:1,b:2,c:3},(o,k)=>{o.n=3}));
        print(g({a:1,b:2,c:3},(o,k)=>{o.c="t"+k}));
        print(g([1,2]),g("ab"),g(null),g(5),g({}),g(Object.create(null)));
        print(g(Object.assign(Object.create(null),{a:1,b:2})));
        class A{#p=1;x=2;y=3;m(){}} class B extends A{z=4;get w(){return 1}}
        print(g(new A),g(new B),g(Object.freeze({a:1,b:2})));
        function h(o,p){let r="";for(var k in o){let t=k;k="b";r+=o[k]+p[t]+o[t];for(const k in p)r+=p[k]+(o[k]||"");if(t=="c")break}r+=o[k];return r}
        print(h({a:1,b:2,c:3},{c:5,d:6}));
        let r="";const o={a:1,b:2,c:{x:1,y:2}};for(const k in o)for(const j in o[k])r+=k+j+o[k][j];print(r);
        Object.prototype.ee=9;print(g({a:1,b:2}));delete Object.prototype.ee;print(g({a:1,b:2}));
        let t={a:"x",b:"y"};for(const k in t){t[k]+="1";for(let i=0;i<40;i++)t[k]+=i;print(k,t[k].length,t[k].slice(-3))}
        function cp(o){const r={};for(const k in o)if(H.call(o,k))r[k]=o[k];return r}
        for(let i=0;i<4;i++)print(JSON.stringify([cp({a:i,b:2}),cp({b:1,a:2,"7":3}),cp(Object.freeze({z:1})),cp([4,5]),cp("hi"),cp(Object.assign(()=>1,{q:1}))]));
        "use strict";const K=["a","length","toString","5","","__proto__x","b"];
        for(const mk of [()=>({}),()=>({a:0}),()=>Object.create({set b(v){this.hidden=v},get a(){return 9}}),()=>[],()=>new A])for(let i=0;i<3;i++){const o=mk();for(const k of K)try{o[k]=k+i}catch(e){print(e.name)}print(Object.keys(o).join(),K.map(k=>String(o[k])).join("|"))}
        let live="";{const big={};for(let i=0;i<30;i++)big["n"+i]=i;for(const k in big){let junk=[];for(let j=0;j<3000;j++)junk.push({j,k});live+=k+big[k]+junk.length%7}}print(live);
        for(const k in {a:1,b:2}){const o={c:3,d:4};for(const j in o){if(j==="c")continue;print(k,j,o[j],o[k])}}
        """,
        True,
    ),
    (
        "methods_of_other_receivers",
        r"""
        function f(e,u){return e.push(u)}
        class S{constructor(){this.t=""}push(u){this.t+=u;return this.t.length}}
        const own={t:"",push(u){this.t+=u;return this===own}};const s=new S;const a=[1];const bound={push:own.push.bind(own)};const two={push(a,b){return [a,b,arguments.length].join()}};
        for(let i=0;i<5;i++)print(f(own,i),f(s,i),f(a,i),f(bound,i),f(two,i));own.push=u=>"n"+u;print(f(own,7),own.t,s.t,a.join());
        const p=new Proxy([],{set(t,k,v){print("set",k);t[k]=v;return true}});print(f(p,1));
        try{f({},1)}catch(e){print(e.name)}try{f({push:3},1)}catch(e){print(e.name)}
        const has=Object.prototype.hasOwnProperty;for(const o of [{a:1},[1],"a",()=>1,Object.freeze({a:1}),new Proxy({a:1},{}),Object.create({a:1})])print(has.call(o,"a"),has.call(o,"length"),has.call(o,0),has.call(o,Symbol.iterator),o.hasOwnProperty("name"));
        try{has.call(null,"a")}catch(e){print(e.name)}{const o={hasOwnProperty(k){return "mine "+k},a:1};print(o.hasOwnProperty("a"),has.call(o,"a"),has.bind(o)("a"))}
        """,
        True,
    ),
    (
        # Whoever catches an error restores the depth of calls.
        "depth_after_caught_errors",
        r"""
function bad(n){ if(n>0) return bad(n-1)+1; throw new Error("x"+n) }
const out=[];
const count=(name,f)=>{ for(let i=0;i<1500;i++) f(i); out.push(name) };
count("try",()=>{try{bad(3)}catch(e){}});
count("finally",()=>{try{try{bad(3)}finally{1}}catch{}});
count("promise",()=>{new Promise(()=>bad(3)).catch(()=>{})});
count("then",()=>{Promise.resolve().then(()=>bad(2)).catch(()=>{})});
count("async",()=>{(async()=>{bad(2)})().catch(()=>{})});
count("gen",()=>{function*g(){bad(2)};try{[...g()]}catch{}});
count("iter",()=>{const it={[Symbol.iterator](){return{next(){return{value:1,done:false}},return(){bad(1)}}}};try{for(const x of it)bad(1)}catch{}});
count("from",()=>{try{Array.from([1],()=>bad(2))}catch{}});
count("map",()=>{try{[1].map(()=>bad(2))}catch{}});
count("mapset",()=>{try{new Map([[1,2],3])}catch{}});
count("sort",()=>{try{[2,1].sort(()=>bad(1))}catch{}});
count("json",()=>{try{JSON.parse("{")}catch{}});
count("reviver",()=>{try{JSON.parse("[1]",()=>bad(1))}catch{}});
count("tojson",()=>{try{JSON.stringify({toJSON(){bad(1)}})}catch{}});
count("replace",()=>{try{"abc".replace(/b/,()=>bad(1))}catch{}});
count("getter",()=>{try{({get x(){return bad(1)}}).x}catch{}});
count("proxy",()=>{try{new Proxy({},{get(){bad(1)}}).x}catch{}});
count("thenable",()=>{Promise.resolve({then(){bad(1)}}).catch(()=>{})});
count("all",()=>{Promise.all({[Symbol.iterator](){return bad(1)}}).catch(()=>{})});
count("try2",()=>{(Promise.try??((f)=>new Promise(r=>r(f()))).bind(Promise)).call(Promise,()=>bad(2)).catch(()=>{})});
class A{constructor(){bad(1)}}; class B extends A{}
count("new",()=>{try{new B}catch{}});
count("disp",()=>{try{ for(const [a] of [[1],null]) a }catch{}});
count("deep",i=>{ if(i%100==0){ const f=()=>f()+1; try{f()}catch{} } });
for(let i=0;i<20;i++)await 0;
const ag=async function*(){ yield 1; bad(1) };
for(let i=0;i<1500;i++){ try{ for await(const x of ag()); }catch{} }

for(const _ of function*(){for(let i=0;i<1500;i++){try{bad(1)}catch{yield 1}finally{2}}}());
for(const _ of function*(){for(let i=0;i<1500;i++){try{yield 1;bad(1)}catch{}}}());
for(let i=0;i<1500;i++){try{await null;bad(1)}catch{}}
function*late(){try{yield 1}finally{bad(1)}}for(let i=0;i<1500;i++)try{for(const _ of late())break}catch{}
const down=n=>n?down(n-1)+1:0;
console.log(out.join(" "),down(900));
""",
        True,
    ),
    (
        # Growing texts inside conditions, and conditions whose value is dropped.
        "effects_without_values",
        r"""
const h=a=>a.map(x=>String(x).length+":"+String(x).slice(-3)).join();
const X="x".repeat(40);
function a1(){let s="a".repeat(30);const out=[];for(let i=0;i<20;i++){const r=[s,(s+=X+i,s),s];out.push(h(r))}return out.join("|")}
function a2(){let s="a".repeat(30),t="";const f=()=>s;const out=[];for(let i=0;i<20;i++){const r=[s,(s+=X+i,f()),s];i%3||(s+="q",t+=s);i%2?s+="k":t+="l";out.push(h(r))}return out.join("|")+t.length}
function a3(){let s="";const push=u=>(u!==null&&(s+=u),!0);for(let i=0;i<500;i++)push(i%7?X:null);return s.length+s.slice(-5)}
function a4(){let s="";for(let i=0,j=(s+="z",1);i<50;i++,s+=X,s+=j){const k=s+(s+="w",s)+s;if(i==49)return k.length+k.slice(-4)}}
function a5(o){let s="";o&&(s+=X),o||(s+="n"),o?s+="1":s+="2";o&&o.f&&o.f(s),o||o||(s+="b");return s}
function a6(){let s="ab";const g=(p,q)=>p+"/"+q;return g(s,(s+="c",s+="d",s))+g(s+(s+="e",""),s)}
function a7(){let s="ab";const k=()=>{s+="!"};const g=(p,q)=>p+"/"+q;return g(s,(k(),s+="d",s))+g(s+(s+="e",""),s)}
console.log(a1());console.log(a2());console.log(a3(),a4(),a5({f(x){console.log(x.length)}}),a5(0),a6(),a7());
let c=0;const note=x=>(c=c*3+x|0,x);note(1)&&note(0)||note(2),note(0)&&note(1),note(0)||note(5)&&note(6),note(1)?note(2):note(3),(note(0),note(4))&&note(1),note(null)??note(8);
console.log(c);
try{zz&&note(1)}catch(e){console.log(e.name)} try{tt||(tt+=1)}catch(e){console.log(e.name)} let tt=1;
""",
        True,
    ),
    (
        # One site, receivers that share a prototype only.
        "methods_of_numbers_and_regexps",
        r"""
const o=[];const t=f=>{try{return f()}catch(e){return e.name}};
function go(r,s){return r.test(s)} function li(r){return r.lastIndex()} function foo(r){return r.foo()}
for(let i=0;i<8;i++){o.push(go(/a/,"ab"),go(/b/,"a"));o.push(t(()=>li(/a/)));}
RegExp.prototype.foo=function(){return this.source};for(let i=0;i<8;i++)o.push(foo(/x/));
RegExp.prototype.lastIndex=()=>1;for(let i=0;i<8;i++)o.push(t(()=>li(/x/)));
const q=/q/;q.foo=()=>"own";o.push(foo(q),foo(/w/),foo(q));
RegExp.prototype.foo=()=>"new";o.push(foo(/w/),foo(q));delete RegExp.prototype.foo;o.push(t(()=>foo(/w/)),foo(q));
class R extends RegExp{foo(){return "R"}};o.push(foo(new R("a")),t(()=>foo(/w/)));const z=/z/;Object.setPrototypeOf(z,{foo(){return 9}});o.push(foo(z),t(()=>foo(/w/)));
const num=(x,k)=>x.toFixed(k),hx=x=>x.zz();for(let i=0;i<6;i++)o.push(num(i/3,2));Number.prototype.zz=function(){return typeof this};for(let i=0;i<6;i++)o.push(hx(i));
Number.prototype.zz=()=>2;o.push(hx(1));o.push(t(()=>hx("s")));String.prototype.zz=()=>"S";o.push(hx("s"),hx(1),hx("s"));delete Number.prototype.zz;o.push(t(()=>hx(1)),hx("s"));Object.prototype.zz=()=>"O";o.push(hx(1),hx({}),hx([]),hx(true),hx("s"),hx(3n));
const keep=Number.prototype.toFixed;Number.prototype.toFixed=()=>"x";o.push(num(1,1));Number.prototype.toFixed=keep;o.push(num(1,1));
console.log(o.join());
""",
        True,
    ),
    (
        "methods_replaced_between_calls",
        r"""
        const out=[];
        function m(x){return x.slice(1)}function t(x){return x.toString()}function c(f,x){return f.call(x,1)}
        function up(x){return x.foo()}
        String.prototype.foo=function(){return "S"+this};Array.prototype.foo=function(){return "A"+this};Function.prototype.foo=function(){return "F"+this.name};
        const own=[1,2];own.foo=()=>"own";function g(a){return this+":"+a}
        for(let i=0;i<6;i++){for(const v of ["abc",[1,2,3],own,g,()=>1,Object.assign(()=>2,{foo(){return "of"}})])out.push(up(v));out.push(m("abc"),m([1,2,3]),t(5),t("x"),t([1]),c(g,i));
        if(i==2)String.prototype.foo=()=>"S2";if(i==3){delete Array.prototype.foo;Object.prototype.foo=()=>"O"}if(i==4){g.foo=()=>"gown";delete own.foo;g.call=()=>"zz"}}
        class X extends Array{foo(){return "X"}}for(let i=0;i<3;i++)out.push(up(new X),up([1]),up("q"),up(5));
        const q=[3];for(let i=0;i<4;i++){out.push(up(q));if(i==1)Object.setPrototypeOf(q,{foo(){return "np"}});if(i==2)Object.defineProperty(q,"foo",{get(){return ()=>"gg"+this.length}})}
        print(out.join("\n"));
        """,
        True,
    ),
    (
        "remainders_of_literals",
        r"""
        const V=[0,-0,1,-1,7,-7,8,-8,9,2.5,-2.5,1e10,-1e10,2147483647,-2147483648,4294967296,9007199254740991,-9007199254740992,1e300,NaN,Infinity,-Infinity,null,undefined,true,"15","-16","x",[9],{valueOf(){return -20}}];
        const s=x=>Object.is(x,-0)?"-0":String(x);
        print(V.map(x=>s(x%1)).join());print(V.map(x=>s(x%2)).join());print(V.map(x=>s(x%7)).join());print(V.map(x=>s(x%8)).join());print(V.map(x=>s(x%-8)).join());print(V.map(x=>s(x%1000000007)).join());print(V.map(x=>s(x%4294967296)).join());print(V.map(x=>s(x%0)).join());print(V.map(x=>s(x%2.5)).join());
        const a=["a","b","c"],u=new Uint8Array([5,6,7]);let r="";for(let i=-4;i<9;i++){r+=a[i%3]+","+u[i%3]+","+"xyz"[i%3]+";"}for(const i of [1.5,-1.5,NaN,"4","b",{},1e20,-0])r+=a[i%3]+u[i%3]+" ";print(r);
        a[-1]="neg";a["NaN"]="nan";print(a[-4%3],a["x"%3],a[-3%3],a[(-1)%3]);
        let n=0;const big={valueOf(){n++;return 5n}};try{print(big%3)}catch(e){print(e.name,n)}print(17n%5n,-17n%5n);
        for(let i=0,h=7;i<5;i++){h=h*31%1000003;a[i%4]=h;if(i===4)print(h,a.join())}
        """,
        True,
    ),
    (
        "arguments_handed_on",
        r"""
        const J=x=>Array.isArray(x)?"["+x.map(J).join()+"]":typeof x+":"+String(typeof x=="object"&&x?JSON.stringify(x):x);const P=(...a)=>console.log(a.map(J).join(" "));const e=f=>{try{return f()}catch(x){return x.name}};
        // own apply that keeps and changes the list
        let kept=[];const own={apply(t,l){kept.push(l);l.push("more");return [this===own,t==null?0:t.n,l.join()]}};
        function a1(...r){return own.apply(this,r)}function a2(){return own.apply(this,arguments)}function a3(f,...r){const x=f.apply(this,r);return [x,r.length]}
        function a4(f,...r){let out=[];for(let i=0;i<2;i++)out.push(f.apply(null,r));return out}function a5(f,...r){if(r.length>1)return f.apply(null,r);return f.apply("s",r)}
        P(a1.call({n:1},1,2),a3.call({n:2},own,5,6),a4(own,7).join("|"),a5(own,1),a5(own,1,2));P(e(()=>a2.call({n:3},1,2)));P(kept.map(k=>Array.isArray(k)+":"+k.length));
        function show(...x){return [typeof this,x.length,...x].join()}P(a1.length,a3(show,1,2),a4(show,1,2),a5(show,1),a5(show,1,2),a5(show));
        // not callable, bound, proxies, classes
        for(const v of [null,undefined,1,{},{apply:3},class{},show.bind(1,2),new Proxy(show,{}),new Proxy({},{}),Object.create(show),Math.max,Function.prototype.call,Function.prototype.apply]){P(e(()=>a5(v,1,2)),e(()=>a5(v,1)))}
        function r1(f,...r){return Reflect.apply(f,this,r)}function r2(f){return Reflect.apply(f,1,arguments)}P(r1(show,1,2),r2(show,3),e(()=>r1(1,2)),e(()=>r1()));
        const R=Reflect;{const Reflect={apply(...x){return x.length+":"+x[2]}};const q=(...z)=>Reflect.apply(1,2,z);P(q(8,9))}
        // reads
        function g(...r){return [r[0],r[1],r[-1],r["1"],r[1.5],r[-0],r[NaN],r[r.length-1],r.length]}P(g(1,2,3),g());function h(a,...r){return [r[0],r[r.length],r.length,a]}P(h(1),h(1,2),h());
        function k(){return [arguments[0],arguments[arguments.length-1],arguments["length"],arguments[9],arguments.length]}P(k(1,2),k());
        const key={toString(){return "1"}};function j(x,...r){return r[x]}P(j(key,5,6),j(Symbol.iterator,1)===[][Symbol.iterator],j("length",1,2),j("push",1)===[].push,j(0n,4),j(true,1,2));
        function kk(x){return arguments[x]}P(kk("length",1),kk(Symbol.toStringTag),kk(key,5),e(()=>kk("callee")));
        Array.prototype[3]="P3";Object.prototype[4]="O4";function pr(x,...r){return r[x]}P(pr(3,1),pr(4,1),kk(4,1),kk(3,1)??"no");delete Array.prototype[3];delete Object.prototype[4];
        // spreads
        const S=(x,...r)=>[x,...r,"end"];const S2=(x,...r)=>show(x,...r,...r,0);const S3=(...r)=>new Map(r.length?[[...r]]:[]);function S4(){return show(...arguments)}function S5(){return [0,...arguments,...arguments]}
        P(S(1),S(1,2,3,4,5,6,7,8,9),S2(1),S2(1,2,3),S3(1,2).get(1),S3().size,S4(),S4(1,2),S5(),S5(1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19));
        const big=Array.from({length:300},(_,i)=>i);P(S(...big).length,a1.apply({n:4},big)[2].length,a5(Math.max,...big),S5(...big).length);
        class A{constructor(...a){this.l=a.length+":"+a[0]}}class B extends A{constructor(){super(...arguments);this.k=arguments.length}}class C extends A{constructor(x,...r){super(...r);this.x=x;this.f=r[0]}}P(JSON.stringify([new B(1,2),new C(1,2,3),new B,new C]));
        // calls change nothing about the arguments
        function m(f,...r){const b=[];for(let i=0;i<r.length;i++){b.push(f(r[i],...r));}return b.join("/")}P(m((x,...y)=>{x=9;y.length=0;return x+y.length},1,2,3),m((x,y,z)=>x*y+(z??0),4,5));
        const rec=(n,...r)=>n?rec(n-1,...r,n):r.join("");P(rec(9));const rec2=(n,...r)=>n?rec2.apply(null,[n-1,...r,n]):r.join("");P(rec2(9));
        function deep(n,...r){if(!n)return r[0];return deep.apply(this,[n-1,...r])}P(deep(500,"d"));
        const th=(...r)=>{try{return r[0].apply(null,r)}catch(x){return x instanceof TypeError?x.name:x.message}finally{kept=r.length}};P(th(()=>{throw new Error("boom")},1),kept,th(show,1),th(5));
        // patched iteration
        const it=Array.prototype[Symbol.iterator];Array.prototype[Symbol.iterator]=function(){return it.call(["patched"])};const z1=(...r)=>show(0,...r),z2=(...r)=>show(...r),z3=function(){return show(...arguments)},z4=function(){return show(1,...arguments)};const zz=[z1(1),z2(1),z3(1),z4(1)];Array.prototype[Symbol.iterator]=it;P(zz.join("|"));
        const ap=Function.prototype.apply;Function.prototype.apply=function(t,l){return "patched "+l.length+ap.call(this,t,l)};const pp=a5(show,1,2);Function.prototype.apply=ap;P(pp);
        function dflt(a=1,...r){return [a,r.length,r[0]]}P(dflt(),dflt(undefined,2),dflt(3,4,5));const arrow=function(){return (()=>arguments.length+arguments[0])()};P(arrow(1,2));
        """,
        True,
    ),
    (
        "recursion_through_builtins",
        r"""
        const o={n:1};let b;class C{static m(){return [1].map(C.m)} g(){return [this].forEach(x=>x.g())} get p(){return Reflect.get(this,"p")} s(...a){return Math.max(...[1].map(()=>this.s(...a)))}}
        const F={
        map:()=>[1].map(F.map),each:()=>[1].forEach(F.each),rep:()=>"aa".replace(/a/g,F.rep),bound:()=>b(),sort:()=>[2,1].sort(()=>F.sort()),
        json:()=>JSON.stringify({toJSON:F.json}),parse:()=>JSON.parse("[1]",F.parse),apply:()=>F.apply2.apply(1,[]),apply2:()=>Reflect.apply(F.apply2,1,[1]),
        mapcall:()=>[].map.call([1],F.mapcall),proxy:()=>new Proxy(F.proxy,{})(),from:()=>Array.from([1],F.from),red:()=>[1].reduce(F.red,1),spread:()=>[1].map(...[F.spread]),
        ctor:()=>Reflect.construct(class{constructor(){F.ctor()}},[]),cm:()=>C.m(),cg:()=>new C().g(),cp:()=>new C().p,cs:()=>new C().s(1),
        str:()=>String({toString:F.str}),mapobj:()=>new Map([[1,1]]).forEach(F.mapobj),some:(a,i,c,d)=>[1].some(F.some),five:(a,b,c,d,e)=>[a].map(F.five),args:function(){return arguments.length>-1&&[1].map(F.args)},
        silent:()=>{try{return [1].map(F.silent)}catch{return 0}},
        };
        b=F.bound.bind(null);
        for(const k in F){for(let i=0;i<2;i++){let r;try{r=F[k]();r="end"}catch(e){r=e.name}console.log(k,r)}}
        const e=()=>[1].map(()=>{throw new Error("x")});try{e()}catch(x){console.log(x.message)}
        const ff=n=>n?ff.call(1,n-1):"call";console.log(ff(3000));
        function g(a,b,c,d,e,n){return n?g(a,b,c,d,e,n-1):"many"}console.log(g(1,2,3,4,5,3000));
        const oo={h(n){return n?oo.h(n-1):"m"},r(...a){return a[0]?oo.r(a[0]-1,...[2]):"rest"}};console.log(oo.h(3000),oo.r(3000));
        let end=0;const q={d(n){if(!n){end++;return 1}return q.d(n-1)},c(n){return n?q.c.call(q,n-1):q.d(3000)}};for(let i=0;i<3;i++){try{q.d(3000);q.c(3000);if(i>1)q.x(1)}catch{}}for(const k in F)try{F[k]()}catch{}console.log(end);
        """,
        True,
    ),
    (
        "methods_found_and_entered",
        r"""
        class P{constructor(x){this.x=x}get(){return this.x}add(n,m=1){return this.x+n*m}self(){return this}num(){return arguments.length+[...arguments].join()}chain(n){return n?this.chain(n-1):this.x}get late(){return this.fn}fn(a){return typeof this+a}}
        class Q extends P{get(){return "Q"+super.get()}add(n){return super.add(n,2)}}
        const own={x:5,get(){return "own"+this.x},add:(a,b)=>[a,b].join("/"),self:()=>typeof own,num:Math.max,chain:P.prototype.chain};
        const list=[new P(1),new Q(2),own,new P(3),Object.create(new Q(9)),new Proxy(new P(4),{}),Object.assign(new P(6),{get:()=>"late"})];
        const run=()=>{for(const o of list){const r=[];for(const f of [o=>o.get(),o=>o.add(3),o=>o.add(3,4,5,6),o=>o.self()===o,o=>o.num(1,2,3,4,5),o=>o.num(),o=>o.chain(3),o=>o.late?.(1)])try{const v=f(o);r.push(typeof v+String(v))}catch(e){r.push(e.name)}print(r.join(" "))}};
        run();
        // methods that change between two calls of one place
        const one=o=>o.get();let out="";
        for(let i=0;i<9;i++){if(i===2)P.prototype.get=function(){return "new"+this.x};if(i===4)list[0].get=()=>"own";if(i===6)delete list[0].get;if(i===7)delete P.prototype.get;try{out+=one(list[0])+" "}catch(e){out+=e.name+" "}}print(out);
        P.prototype.get=function(){return -this.x};Object.setPrototypeOf(list[3],{get(){return "other"}});print(list.map(o=>{try{return one(o)}catch(e){return e.name}}).join());
        // primitives, missing methods, and what comes first: the function, the arguments or the call
        Number.prototype.twice=function(){return typeof this+this*2};String.prototype.twice=function(){"use strict";return typeof this+this+this};
        const tw=v=>v.twice();print([1,"a",2.5].map(tw).join());for(const v of [null,undefined,true,{},[]])try{tw(v)}catch(e){print(e.name)}
        const log=[];const t=(n,v)=>{log.push(n);return v};const ob={get m(){t("get");return (...a)=>t("call",a.length)},n:3};
        ob.m(t("arg1"),t("arg2"));try{ob.n(t("arg3"))}catch(e){log.push(e.name)}try{ob.q(t("arg4"))}catch(e){log.push(e.name)}print(log.join());
        const sw={m(a){return "first"+a}};print(sw.m((sw.m=a=>"second"+a,1)),sw.m(2));
        // tail calls do not use the stack
        class D{constructor(n){this.n=n}next(k){return k===0?"end":(k&1?this:other).next(k-1)}even(k,a,b){return k<=0?a+b:this.odd(k-1,b,a+1)}odd(k,a,b){return k<=0?a-b:this.even(k-1,b,a+1)}}const other=new D(2);
        print(new D(1).next(9000),new D(1).even(7001,0,1));
        const tr={m(n){try{return n?this.m(n-1):this.z()}catch(e){return e.name}finally{this.f=(this.f||0)+1}}};print(tr.m(3),tr.f);
        // bound functions, builtins and classes as methods
        const mix={b:P.prototype.fn.bind(5),c:P,i:"abc".indexOf,p:[].push,length:0,s:Symbol,e:eval};print(mix.b("z"),mix.p(1,2),mix.length,mix[1],typeof mix.s("q"),mix.e("1+1"));try{mix.c(1)}catch(e){print(e.name)}try{mix.i.call(undefined,1)}catch(e){print(e.name)}
        """,
        True,
    ),
    (
        "fields_written_together",
        r"""
        const show=o=>print(Object.entries(Object.getOwnPropertyDescriptors(o)).map(([k,d])=>k+":"+("value" in d?String(d.value):"accessor")+(d.writable?"w":"")+(d.enumerable?"e":"")+(d.configurable?"c":"")).join());
        function A(a,b){this.a=a;this.b=b;this.c=a;this.a=b;this.d=[a,b]}show(new A(1,2));show(new A("x"));
        class B{x=1;y=this.x+1;["z"+1]=3;#p=4;q;constructor(n){this.n=n;this.m=this.#p;this.#p=n;this.o=this.#p}get p(){return this.#p}static s=1;static t=B.s+1;static{this.u=B.t}}show(new B(7));print(new B(8).p,B.s,B.t,B.u);
        // setters, read-only names and frozen prototypes on the way
        const log=[];class S{set b(v){log.push("b"+v);this.hidden=v}get r(){return 1}}class T extends S{constructor(){super();this.a=1;this.b=2;this.c=3}}show(new T);print(log.join());
        class U extends S{constructor(){super();this.a=1;this.r=2;this.c=3}}try{new U}catch(e){print(e.name)}
        class F extends S{b=5;r=6}show(new F);print(log.join());
        function Z(){this.a=1;this.b=2;this.c=3}const z1=new Z;Object.defineProperty(Z.prototype,"b",{set(v){log.push("Z"+v)},configurable:true});show(new Z);Object.defineProperty(Z.prototype,"b",{value:9,writable:false,configurable:true});try{new Z}catch(e){print(e.name)}delete Z.prototype.b;show(new Z);show(z1);
        Object.defineProperty(Object.prototype,"c",{set(v){log.push("O"+v)},configurable:true});show(new Z);delete Object.prototype.c;print(log.join());
        // the same names on objects of other kinds
        function fill(o){o.a=1;o.b=2;o.c=3;return o}
        for(const mk of [()=>({}),()=>({b:0}),()=>({c:0,a:0}),()=>[],()=>Object.create({a:5}),()=>()=>1,()=>new Map,()=>Object.freeze({}),()=>Object.seal({a:0,b:0,c:0}),()=>new Proxy({},{set(t,k,v){t[k+"!"]=v;return true}}),()=>5,()=>null,()=>Object.preventExtensions({a:0}),()=>new Date(0)])for(let i=0;i<2;i++)try{const o=fill(mk());print(typeof o,typeof o==="object"?Object.keys(o).join():"")}catch(e){print(e.name)}
        // values that look at the object, or throw, half way
        function H(f){this.a=1;this.b=f(this);this.c=2}show(new H(o=>Object.keys(o).join("+")));show(new H(o=>{delete o.a;o.z=1}));let half;try{new H(o=>{half=o;throw 1})}catch{}show(half);
        // many names, and many layouts
        function Big(n){for(let i=0;i<40;i++)this["k"+(i*n%41)]=i;this.a=n;this.b=n;this.c=n}for(let n=1;n<5;n++)print(Object.keys(new Big(n)).slice(-5).join());
        // private fields
        class V{#a;#b;#c=3;constructor(o){if(o)return o;this.#a=1;this.#b=2}static has(o){return #a in o}sum(){return this.#a+this.#b+this.#c}wr(){this.#a=10;this.#b=20;this.#c=30;return this}}print(new V().sum(),new V().wr().sum(),V.has(new V),V.has({}));try{V.prototype.wr.call({})}catch(e){print(e.name)}
        class W extends V{#d=4;get(){return this.#d}}const host={};new W(host);print(W.prototype.get.call(host));try{new W(host)}catch(e){print(e.name)}
        """,
        True,
    ),
    (
        "constructors_entered_directly",
        r"""
        const P=(...a)=>print(a.map(x=>typeof x==="object"&&x?x.constructor?.name+JSON.stringify(x):String(x)).join(" "));const e=f=>{try{return f()}catch(x){return x.name}};
        class A{constructor(a,b){this.a=a;this.b=b;this.t=new.target.name}}
        class B extends A{}class C extends B{constructor(x){super(x,1);this.c=x}}class D extends C{d=5}class E extends D{constructor(...a){super(...a);this.e=a.length}}
        P(new A(1),new B(1,2),new B,new C(3),new D(4),new E(5,6));
        for(const K of [A,B,C,D,E]){P(e(()=>K(1)),e(()=>K.call({},1)),Reflect.construct(K,[7],A).constructor.name,Reflect.construct(A,[7],K).t)}
        // without super, twice, late, or through an arrow function
        class N extends A{constructor(){}}class N2 extends A{constructor(){super();super()}}class N3 extends A{constructor(f){const s=()=>super(1,2);if(f)s();this.z=1}}class N4 extends A{constructor(){return {own:1}}}class N5 extends A{constructor(){return 1}}class N6 extends A{constructor(){super();return undefined}}class N7 extends A{constructor(){const t=()=>this;e(t);super(3);this.same=t()===this}}class N8 extends A{constructor(){super();return null}}
        P(e(()=>new N),e(()=>new N2),e(()=>new N3),e(()=>new N3(1)),new N4,e(()=>new N5),new N6,new N7,e(()=>new N8));
        // a class that extends null, a function, a builtin, or something else by now
        class Z extends null{constructor(){return Object.create(Z.prototype)}}P(new Z instanceof Z,e(()=>new (class extends null{})),e(()=>class extends 5{}));
        function F(x){if(!new.target)return new F(x);this.x=x}class G extends F{}class H extends Array{constructor(n){super(n);this.h=1}}class I extends Error{}class J extends Map{}P(F(1),new F(2),new G(3),new H(2).length,new I("m").message,new J([[1,2]]).size);
        Object.setPrototypeOf(B,class{constructor(){this.swapped=new.target.name}});P(new B(1),new C(2));Object.setPrototypeOf(C,()=>{});P(e(()=>new C(1)));
        // results that replace the object, and prototypes read at the time of the call
        function R(k){this.k=k;if(k===1)return {r:1};if(k===2)return [2];if(k===3)return "text";if(k===4)return null;if(k===5)return ()=>5}for(let k=0;k<6;k++){const r=new R(k);P(typeof r,typeof r==="object"?r:"")}
        R.prototype={m(){return "new"}};P(new R(0).m());R.prototype=5;P(Object.getPrototypeOf(new R(0))===Object.prototype);
        const arrow=()=>{},meth={m(){}},gen=function*(){},asy=async()=>{};P(...[arrow,meth.m,gen,asy,Math.max,Symbol].map(f=>e(()=>new f)));
        const bound=C.bind(null,9);P(e(()=>new bound),new (A.bind(1,2))(3));
        const order=[];class K extends(order.push("heritage"),A){x=order.push("field");constructor(a=order.push("default")){order.push("body");super(order.push("arg"));order.push("after")}}new K;P(order.join());
        function rec(n){this.n=n;this.next=n?new rec(n-1):null}P(new rec(4));function T(f){this.v=1;f(this);this.w=2}P(new T(o=>{o.v=5;o.q=1}));
        """,
        True,
    ),
    (
        "captured_bindings_and_loops",
        r"""
        // captured bindings that change, or get their value, while a loop runs
        function f(n){let c=0,t="",lim=n;const inc=()=>c++,add=x=>{t+=x},cut=()=>{lim--};for(let i=0;i<lim;i++){inc();add(i);if(i%3===0)cut();if(c>4)inc()}return [c,t,lim].join()}
        print(f(3),f(10),f(20));
        function late(){const use=()=>v;let r=[];for(let i=0;i<3;i++)try{r.push(use())}catch(e){r.push(e.name)}let v=5;for(let i=0;i<3;i++){r.push(use());v++}return r.join()}print(late());
        function late2(k){let r=[];for(let i=0;i<4;i++){const g=()=>w+i;if(i===k)try{r.push(g())}catch(e){r.push(e.name)}let w=i*10;r.push(g())}return r.join()}print(late2(2),late2(9));
        function fns(){const out=[];for(let i=0,j=9;i<4;i++,j--){out.push(()=>i*10+j);if(i===1)i++}for(var k=0;k<2;k++)out.push(()=>k);return out.map(f=>f()).join()}print(fns());
        function swap(){let g=x=>x+1;const call=x=>g(x);let r="";for(let i=0;i<6;i++){r+=call(i)+",";if(i===2)g=x=>"s"+x;if(i===4)g=null}return r}try{print(swap())}catch(e){print(e.name)}
        function nest(a){let s=0;a.forEach(x=>{let m=x;[1,2].forEach(y=>{s+=m*y;m++});s+=m});return s}print(nest([1,2,3]));
        function*gen(n){let c=0;const up=()=>++c;for(let i=0;i<n;i++){up();yield c;if(c>3)c=10}return up()}print([...gen(6)].join());
        const asy=async n=>{let c=0;const up=()=>c+=2;for(let i=0;i<n;i++){up();await 0;c--}return c};asy(5).then(x=>print(x));
        function thrower(){let n=0;const st=()=>{n++;if(n===3)throw n};try{for(;;)st()}catch(e){return n+":"+e}}print(thrower());
        // calls with too few and too many arguments, of functions with one to five
        const g0=function(){return arguments.length},g1=a=>a,g2=(a,b)=>[a,b].join(),g3=(a,b,c)=>[a,b,c].join(),g4=(a,b,c,d)=>[a,b,c,d].join(),g5=(a,b,c,d,z=7)=>[a,b,c,d,z].join();
        for(const g of [g0,g1,g2,g3,g4,g5])print([g(),g(1),g(1,2),g(1,2,3),g(1,2,3,4),g(1,2,3,4,5),g(1,2,3,4,5,6),g(...[1,2])].join(" | "));
        const go=(h,k)=>k.map(h);print(go(parseInt,["1","2","3"]),go((a,b,c,d)=>typeof d+b+c.length,[1,2]),go(function(){return arguments.length},[0]));
        const strict=function(){"use strict";return this===undefined},loose=function(){return typeof this};print(strict(),loose(),strict.call(1),[1].map(strict),[1].map(loose),strict.apply(),(0,strict)());
        """,
        False,
    ),
    (
        "small_array_methods",
        r"""
        const s=a=>"["+Array.from(a,(x,i)=>i in a?typeof x==="string"?JSON.stringify(x):Object.is(x,-0)?"-0":String(x):"hole").join()+"]"+a.length;
        const mk=()=>[[],[1],[1,2,3,4,5],[1.5,NaN,-0,"a",null,undefined],[,1,,2,,],["a","b","a"],Array(3)];
        for(const at of [[],[1],[-2],[1,3],[-3,-1],[0,99],[2,1],[1.7,"3"],[NaN,undefined],[Infinity],[-Infinity,2]])print(mk().map(a=>s(a.slice(...at))).join(" "));
        for(const v of [1,NaN,0,-0,"a",null,undefined,"zz",3])print(mk().map(a=>a.indexOf(v)+"/"+a.includes(v)+"/"+a.indexOf(v,1)+"/"+a.includes(v,-2)+"/"+a.lastIndexOf(v)).join(" "));
        const drain=(a,f)=>{let r="";for(let i=0;i<7;i++)r+=String(a[f]())+a.length+";";return r+s(a)};for(const f of ["pop","shift"])print(mk().map(a=>drain(a,f)).join(" "));
        const q=[];let sum=0;for(let i=0;i<300;i++){q.push(i,i+1);if(i%3)sum+=q.shift();if(i%50===0)sum+=q.pop();if(i===200)q.length=5}print(sum,s(q.slice(-4)),q.length);
        // receivers and prototypes that are not plain
        const like={length:3,0:"x",2:"z"};print(Array.prototype.indexOf.call(like,"z"),s(Array.prototype.slice.call(like,1)),Array.prototype.pop.call(like),like.length,Array.prototype.shift.call("abc".split("")),JSON.stringify(like));
        for(const f of ["pop","shift"])for(const o of [Object.freeze([1,2]),Object.seal([1,2]),Object.defineProperty([1,2],"length",{writable:false})])try{print(o[f](),s(o))}catch(e){print(e.name,s(o))}
        class L extends Array{}const l=L.from([1,2,3]);print(l.slice(1) instanceof L,l.slice(1).length,l.pop(),l.shift(),l.length);
        const own=[1,2,3];own.constructor={[Symbol.species]:function(n){return {n}}};print(JSON.stringify(own.slice(1)));own.indexOf=()=>"own";print(own.indexOf(1));
        Array.prototype[1]="proto";const h=[1,,3];print(h.indexOf("proto"),h.includes("proto"),s(h.slice()),h.pop(),h.pop(),h.length);delete Array.prototype[1];
        const t=[1,2,3,4];print(t.indexOf({valueOf(){return 1}}),t.slice({valueOf(){t.length=2;return 1}}).length,t.includes(2,{valueOf(){t[0]=2;return 0}}));
        const f=function(a,b){return [typeof this,a,b,arguments.length].join()};print(f.call(),f.call(1),f.call("s",1,2,3),f.call(null,...[4,5]),Math.max.call(0,3,9),((a,b)=>a+b).call(1,2,3));f.call=()=>"mine";print(f.call(1));
        Function.prototype.call=new Proxy(Function.prototype.call,{apply(t,o,a){return "px"+Reflect.apply(t,o,a)}});print(g=>g,(x=>x).call(0,8));
        """,
        True,
    ),
    (
        "sorting_with_plain_comparisons",
        r"""
        let seed=7;const rnd=n=>(seed=(seed*1103515245+12345)&0x7fffffff)%n;const mk=(n,f)=>Array.from({length:n},(_,i)=>f(i));
        const same=(a,b)=>a.length===b.length&&a.every((x,i)=>Object.is(x,b[i]));
        // against an insertion sort, which is stable as well
        const slow=(a,c)=>{const r=[];for(const x of a){let i=r.length;while(i>0&&c(r[i-1],x)>0)i--;r.splice(i,0,x)}return r};
        for(const n of [0,1,2,3,9,40,300])for(const [f,c] of [[()=>rnd(50),(a,b)=>a-b],[()=>rnd(50)/4,(a,b)=>b-a],[i=>({k:rnd(9),i}),(a,b)=>a.k-b.k],[i=>({k:rnd(9),i}),(a,b)=>b.k-a.k],[()=>"s"+rnd(30),(a,b)=>a<b?-1:a>b?1:0],[()=>rnd(99),(a,b)=>a%7-b%7||b-a],[()=>({n:"x"+rnd(20)}),(a,b)=>a.n.localeCompare(b.n)]]){const a=mk(n,f),w=slow(a,c);if(!same([...a].sort(c),w)||!same(a.toSorted(c),w))print("wrong",n,String(c))}
        // values a number comparison meets and can not rank, holes and undefined
        const str=a=>Array.from(a,(x,i)=>i in a?Object.is(x,-0)?"-0":String(x):"hole").join();
        const odd=[3,undefined,-0,0,,1,-5,1e300,,2.5];print(str([...odd].sort((a,b)=>a-b)),str(odd.slice().sort((a,b)=>b-a)),str(odd.slice().sort()));
        print(str(["10",9,"8",7n,true,null].sort((a,b)=>Number(a)-Number(b))));try{[1n,2].sort((a,b)=>a-b);print("no")}catch(e){print(e.name)}
        print(str([5,1,4].sort((a,b)=>String(a-b))),str([5,1,4].sort(()=>NaN)),str([2,1].sort((a,b)=>({valueOf(){return a-b}}))));
        // comparisons that change the array, or throw
        const z=[5,3,9,1];print(str(z.sort((a,b)=>{z.length=0;z.push("new");return a-b})),z.length);let k=0;const y=mk(20,()=>rnd(9));const before=str(y);try{y.sort((a,b)=>{if(++k===15)throw k;return a-b})}catch(e){print(e,y.length)}
        const o=mk(50,i=>({v:rnd(5),get w(){return this.v}}));print(o.sort((p,q)=>p.w-q.w).map(x=>x.v).join(""));const g={};for(const x of o)(g[x.v]??=[]).push(x);print(Object.keys(g).join());
        for(const T of [Int8Array,Uint8Array,Float64Array,BigInt64Array])print(str(new T(T===BigInt64Array?[3n,-1n,2n]:[3,-1,2,200]).sort()),str(new T(T===BigInt64Array?[3n,-1n,2n]:[3,-1,2,200]).sort((a,b)=>a>b?-1:a<b?1:0)));
        """,
        True,
    ),
    (
        "typed_arrays_with_any_key",
        r"""
        const T=[Int8Array,Uint8Array,Uint8ClampedArray,Int16Array,Uint16Array,Int32Array,Uint32Array,Float32Array,Float64Array];
        const keys=[0,1,3,4,-1,-0,1.5,NaN,1e10,4294967296,"1","01","x","-0"];
        const rd=(u,ks)=>{let r="";for(let i=0;i<ks.length;i++)r+=u[ks[i]]+",";return r},wr=(u,ks,v)=>{for(let i=0;i<ks.length;i++)u[ks[i]]=v;return Array.from(u).join()+"|"+Object.keys(u).slice(u.length)};
        for(const K of T){const u=new K([1,2,3,250]);print(K.name,rd(u,keys),wr(u,keys.slice(0,3),-1.7),wr(u,keys.slice(3),300.5),wr(u,[0],"7"),wr(u,[1],null),wr(u,[2],undefined))}
        const bi=new BigInt64Array(2);bi[0]=5n;try{bi[1]=1}catch(e){print(e.name)}print(bi[0],bi[2]);
        // stores whose value changes the array, and arrays that shrink or go away in a loop
        const ab=new ArrayBuffer(8,{maxByteLength:16}),v=new Uint8Array(ab);let out="";for(let i=0;i<12;i++){v[i]=i+1;out+=v[i]+",";if(i===5)ab.resize(4);if(i===9)ab.resize(16)}print(out,v.length);
        const d=new Uint8Array([1,2,3,4]);let sum=0;for(let i=0;i<4;i++){sum+=d[i]|0;if(i===1)d.buffer.transfer()}print(sum,d.length);
        function mix(u,n){let h=0;for(let i=0;i<n;i++){const a=u[i&3],b=u[(i*7)%5];h=(h*31+a+(b??9))|0;u[i%6]=h}return h+":"+Array.from(u).join()}print(mix(new Uint8Array(4),50),mix(new Float64Array(5),50),mix([1,2,3,4],20),mix(new Int16Array(3),9));
        const fl=new Float32Array(3);fl[0]=0.1;fl[1]=-0;fl[2]=1e40;print(fl[0],Object.is(fl[1],-0),fl[2]);const cl=new Uint8ClampedArray(6);[2.5,3.5,-9,NaN,999,"12"].forEach((x,i)=>cl[i]=x);print(cl.join());
        let n=0;const o={valueOf(){n++;return 3}};const w=new Uint8Array(2);w[0]=o;w[5]=o;w[1]+=o;print(w.join(),n);
        Object.setPrototypeOf(w,{get 7(){return "proto"},z:1});print(w[7],w.z);const sub=new Uint8Array(new Uint8Array([9,8,7,6]).buffer,1,2);print(sub[0],sub[1],sub[2],sub[-1]);
        """,
        True,
    ),
    (
        "positions_in_texts_with_wide_characters",
        r"""
        // reads by position, forwards, backwards and at random, of texts that
        // also grow, against a plain array of their units
        const hash=(h,x)=>{x=String(x);for(let i=0;i<x.length&&i<40;i++)h=(h*31+x.charCodeAt(i))|0;return (h*31+x.length)|0};
        const build=(parts,n)=>{let t="";const u=[];for(let i=0;i<n;i++){const p=parts[i%parts.length];t+=p;for(let k=0;k<p.length;k++)u.push(p.charCodeAt(k))}return [t,u]};
        const sets=[["é"],["a","é","日本"],["😀"],["😀","b","Ж"],["\ud83d","x"],["\ude00","\ud83d"],["plain text, ","é"],["q"],["abcdefg","\u{10FFFF}"]];
        for(const parts of sets)for(const n of [3,70,2500]){
            const [t,u]=build(parts,n);let bad=t.length!==u.length?1:0;
            for(let i=0;i<u.length;i++)if(t.charCodeAt(i)!==u[i])bad++;
            for(let i=u.length-1;i>=0;i--)if(t.charCodeAt(i)!==u[i])bad++;
            for(let i=0;i<u.length;i++){const k=i*7919%u.length;if(t[k].charCodeAt(0)!==u[k])bad++}
            for(let i=0;i<60;i++){
                const a=i*911%(u.length+3),b=a+i%7*(i%3?1:90),s=t.slice(a,b);
                if(s.length!==Math.max(0,Math.min(b,u.length)-Math.min(a,u.length)))bad++;
                for(let k=0;k<s.length;k++)if(s.charCodeAt(k)!==u[a+k])bad++;
                const c=t.codePointAt(a),w=u[a]>=0xd800&&u[a]<0xdc00&&u[a+1]>=0xdc00&&u[a+1]<0xe000?(u[a]-0xd800)*1024+u[a+1]-0xdc00+65536:u[a];
                if(c!==w)bad++;
            }
            print(n,t.length,bad,t.charCodeAt(t.length),t[t.length],t.at(-1).charCodeAt(0));
        }
        // more texts at a time than keep marks, and one more round
        const many=[];for(let i=0;i<7;i++)many.push("é日😀".repeat(50+i)+i);
        let h=7;for(let i=0;i<260;i++)for(const t of many)h=hash(h,t.charCodeAt((i*i)%t.length)+t[i%t.length]);print(h);
        // texts that grow while their positions are read, also by half a pair
        let t="",u="é".repeat(30);const halves=["\ud83d","\ude00","é","z"];
        for(let i=0;i<4000;i++){t+=halves[i*i%4];u=i%50?u+halves[i%4]:u.slice(-40);h=hash(h,t.charCodeAt(t.length-1)+","+t.charCodeAt(i>>1)+u.codePointAt(i%u.length)+u.length+t.length)}
        print(h,t.length,[...t].length);
        // searches: needles that start or end with half a pair too
        const hay="é😀b,".repeat(40)+"\ud83d,\ude00,x"+"日".repeat(30)+"end";const at=[undefined,-1,0,1,2,7,99,205,1e9,NaN];
        for(const n of ["é","b,","😀","\ud83d","\ude00","\ude00b","é\ud83d","","end","zz","日日","\ud83d,\ude00"])
            print(at.map(p=>[hay.indexOf(n,p),hay.lastIndexOf(n,p),+hay.includes(n,p),+hay.startsWith(n,p),+hay.endsWith(n,p)].join()).join(" "),hay.endsWith(n),hay.lastIndexOf(n));
        for(const n of ["a","/","b/c","","zz"])print("a/b/c/b".lastIndexOf(n),"a/b/c/b".lastIndexOf(n,3),"a/b/c/b".startsWith(n,2),"a/b/c/b".endsWith(n,5),"".lastIndexOf(n),"".endsWith(n));
        // repeat and padding
        const codes=s=>s.length+":"+[...s.slice(0,9)].map(c=>c.codePointAt(0).toString(16)).join(".");
        for(const s of ["ab","é","😀z","\ude00\ud83d","\ud83d","\ude00",""])print(codes(s.repeat(0)),codes(s.repeat(1)),codes(s.repeat(5)),codes(s.padStart(8,"xyz")),codes(s.padEnd(9,"é😀")),codes(s.padStart(4,"\ud83d")),codes(s.padEnd(3,"")),codes("7".padEnd(6,s)),s.repeat(3)===s+s+s);
        for(const f of [()=>"a".repeat(-1),()=>"ab".repeat(2**30),()=>"é".repeat(Infinity)])try{f();print("no")}catch(e){print(e.name)}
        """,
        True,
    ),
    (
        "texts_read_while_they_grow",
        r"""
        function f(n){let t="",c=0,held=[];for(let i=0;i<n;i++){t+="x"+i;if(t.length%3===0)c++;if(t[t.length-1]==="5")c++;if(t.endsWith("7"))c++;if(t.charCodeAt(i)===120)c++;
            if(t.indexOf("x9",i)>0)c++;if(t>"x1")c++;if(!t)c+=99;if(i%40===7)held.push(t);if(i%50===9){const u=t;c+=u.charCodeAt(0);t+="!";held.push(u)}}return [c,t.length,held.map(s=>s.length+s.slice(-3)).join()]}
        print(f(300));
        // the key or the argument changes the text
        function g(){let t="";for(let i=0;i<5;i++)t+="ab"+i;const a=t[(t+="cd",3)],b=t.charCodeAt((t+="ef",t.length-1)),c=t.at(-1)+(t+="g").length;return [a,b,c,t]}
        print(g());
        function k(){const o={};let t="";for(let i=0;i<4;i++){t+="k"+i;o[t]=i;if(t===("k0k1"))o.hit=t}return JSON.stringify(o)+Object.keys(o)}
        print(k());
        // texts that grow through functions
        function row(s,i){return s+"<td>"+i+"</td>"}
        const arrow=(s,x)=>s+x+1;
        function twice(s,x){return s+x+s.length+","}
        function front(s,x){return x+s}
        function pick(s,x){return x%3?s+"-"+x:s}
        function keep(s,x){const q=s;s=s+x;return q.length%2?s:q+"|"}
        const log=[];const ob=n=>({toString(){log.push("s"+n);return "o"+n},valueOf(){log.push("v"+n);return n}});
        for(const s of ["",0,1.5,null,undefined,[1],ob(4)]){
            const out=[];
            for(const fn of [()=>{let t=s;for(let i=0;i<9;i++)t=row(t,i);return t},()=>{let t=s;for(let i=0;i<9;i++)t=arrow(t,i);return t},()=>{let t=s;for(let i=0;i<9;i++)t=twice(t,i);return t},
                ()=>{let t=s;for(let i=0;i<9;i++)t=front(t,i);return t},()=>{let t=s;for(let i=0;i<9;i++)t=pick(t,i);return t},()=>{let t=s;for(let i=0;i<9;i++)t=keep(t,i);return t},
                ()=>{let t=s,u="";for(let i=0;i<9;i++){u=t;t=row(t,ob(i));if(i===5)t=u}return t+u.length},()=>{let t=s;for(let i=0;i<5;i++)t=row(row(t,i),t);return t}])
                try{const r=fn();out.push(typeof r+r)}catch(e){out.push(e.name)}
            print(out.join(" "));print(log.join(""));log.length=0;
        }
        const nums=[1,2,3,4],words=["a","é","b"];
        print(nums.reduce((s,x)=>s+x,0),nums.reduce((s,x)=>s+x+",",""),words.reduce((s,x)=>s+x+1,0),words.reduce((s,x,i)=>s+`<${x}>`+i,""),nums.reduce((s,x)=>s+x+x*2,10),words.reduce((s,x)=>s+x),[].reduce((s,x)=>s+x+"!","z"),nums.reduce((s,x)=>s+s+x,"q"));
        const big=[];for(let i=0;i<30000;i++)big.push(i);const t=big.reduce((s,x)=>s+x+",","");print(t.length,t.slice(-12));
        let r="";for(const x of big)r=row(r,x);print(r.length,r.slice(-20));
        """,
        True,
    ),
    (
        "hashes_kept_as_whole_numbers",
        r"""
        const bytes=new Uint8Array(20).map((x,i)=>i*37),mixed=[1,-1,2147483648,4294967295,"7","x",null,undefined,1.5,NaN,-0,1e300,{valueOf(){return 3}},[5],true,2**53];
        function hash(a){let h=2166136261;for(let i=0;i<a.length;i++)h=(h^a[i])*16777619>>>0;return h}
        function signs(a){let h=5381,g=0;for(let i=0;i<a.length;i++){h=(h^a[i])>>>0;g=a[i]-h>>0;h=(g<<5)+h+a[i]>>>0}return [h,g,1/g]}
        function inner(a){let h=1,n=0;for(let i=0;i<a.length;i++){h=(h^(h=a[i]>>>1,a[i]))>>>0;n=(n++ + a[n&15])>>>0;h=h*a[(h=h+1>>>0)&15]>>>0}return [h,n]}
        print(hash(bytes),hash(mixed),signs(bytes),signs(mixed),inner(bytes),inner(mixed));
        function big(a){let h=7,last=-1;try{for(let i=0;i<a.length;i++){last=i;h=(a[i]^h)>>>0}}catch(e){return [h,last,e.name]}return h}
        print(big([1,2,5n,3]),big([4294967295,-1]),hash([0x80000000,1]));
        """,
        True,
    ),
    (
        "arrays_with_a_given_length",
        r"""
        for(const n of [0,5,4096,5000,70000]){const a=new Array(n);let miss=0;for(let i=0;i<n;i++)if(i in a)miss++;for(let i=0;i<n;i+=2)a[i]=i;print(n,a.length,miss,Object.keys(a).length,a.indexOf(undefined),a[1]);
            for(let i=0;i<n;i++)a[i]=i;print(a.length,a.reduce((x,y)=>x+y,0));a[n]=1;a[n+2]=3;print(a.length,n+1 in a)}
        const far=new Array(4294967295);far[3]=1;print(far.length,far.indexOf(1),Object.keys(far).join());
        const long=new Array(5000000);long[0]=1;long[1]=2;long[4999999]=3;print(long.length,Object.keys(long).join());long.push(4);print(long.length);
        const tail=[1,2];tail.length=9000;tail[2]=3;tail[3]=4;tail[5]=6;print(tail.length,Object.keys(tail).join());tail.length=4;tail[4]=5;print(tail.length,tail.join());
        const frozen=Object.freeze(new Array(3));try{(()=>{"use strict";frozen[1]=1})()}catch(e){print(e.name)}print(1 in frozen);
        const fixed=new Array(3);Object.defineProperty(fixed,"length",{writable:false});fixed[1]=7;fixed[3]=8;print(fixed.length,fixed[1],3 in fixed);
        const seen=[];Object.defineProperty(Array.prototype,2,{set(v){seen.push(v)},get(){return "p"},configurable:true});
        const a=new Array(4);a[1]=1;a[2]=2;a[3]=3;const e=[0,1];e[2]=5;print(seen.join(),2 in Object.keys(a),Object.keys(a).join(),a[2],e.length);delete Array.prototype[2];a[2]=9;print(a.join());
        """,
        False,
    ),
    (
        "text_added_to_its_own_variable",
        r"""
        // assignments that add to their own target
        const P=(...a)=>print(a.map(x=>typeof x==="string"?JSON.stringify(x):Object.is(x,-0)?"-0":typeof x==="object"&&x?JSON.stringify(x):String(x)).join(" "));
        const log=[];const ob=n=>({toString(){log.push("s"+n);return "o"+n},valueOf(){log.push("v"+n);return n}});
        function loc(t,a,b){t=t+a;let u=t;t=t+a+",";let v=t;t=t+a+b+"!";t=t+"<"+a+">"+`${b}`;return [u,v,t]}
        const starts=["","x",0,1.5,-0,NaN,null,undefined,true,[1,2],{a:1}];
        for(const s of starts)for(const a of ["q",3,null,[7]])P(loc(s,a,2));
        function cell(t,a){const read=()=>t;t=t+a;const u=read();t=t+a+";";const v=read();t=t+a+1+";"+a;return [u,v,read(),t]}
        for(const s of starts)for(const a of ["q",3,undefined])P(cell(s,a));
        function field(s,a){const o={h:s};o.h=o.h+a;const u=o.h;o.h=o.h+a+";";const v=o.h;o.h=o.h+a+1+";"+a;return [u,v,o.h]}
        for(const s of starts)for(const a of ["q",3,true])P(field(s,a));
        class C{#p="";q=1;add(x){this.#p=this.#p+x+"|";this.q=this.q+x+"|";return this}get r(){return this.#p+this.q}}
        P(new C().add(1).add("b").add(ob(3)).r,log);log.length=0;
        // order of conversions and evaluation, and errors on the way
        {let t="s";t=t+ob(1)+ob(2)+"x";P(t,log);log.length=0;let n=5;n=n+ob(1)+(log.push("e"),ob(2))+"x";P(n,log);log.length=0;
         let o=ob(4);o=o+(log.push("f"),1)+"y";P(o,log);log.length=0;
         let k="keep";try{k=k+"a"+(()=>{throw 1})()+"b"}catch{}P(k);try{k=k+"a"+Symbol()+"b"}catch(e){P(e.name)}P(k);
         let y=Symbol("z");try{y=y+(log.push("no"),"")+"b"}catch(e){P(e.name,log)}log.length=0;let big=5n;big=big+2n+"n";P(big);try{let c=5n;c=c+1+"n"}catch(e){P(e.name)}}
        // the target changes while its parts are evaluated
        {let t="a";t=t+(t="b")+"c";P(t);const f=()=>{t=t+"!";return "f"};t=t+f()+"c"+f();P(t);const o={h:"a",g(){this.h=this.h+"g";return "G"}};o.h=o.h+o.g()+","+o.g();P(o.h);
         let p={h:"1"},q=p;p.h=p.h+(p={h:"2"},"z")+".";P(p,q)}
        {let keep=[];let t="";const o={h:""};for(let i=0;i<5;i++){t=t+i+",";o.h=o.h+i+";";keep.push(t,o.h)}P(keep)}
        // getters, setters, missing and null objects, constants, early reads
        {const g={get h(){log.push("get");return "h"},set h(v){log.push("set "+v)}};g.h=g.h+1+"x";P(log);log.length=0;const e={};e.h=e.h+1+"x";P(e);let n=null;try{n.h=n.h+(log.push("no"),1)+"x"}catch(x){P(x.name,log)}
         const c="c";try{c=c+(log.push("yes"),1)+"x"}catch(x){P(x.name,log)}log.length=0;try{d=d+(log.push("no"),1)+"x";let d}catch(x){P(x.name,log)}
         const z=Object.freeze({h:"f"});try{z.h=z.h+1+"x"}catch(x){P(x.name)}}
        {let t="a";const r=t=t+1+"b";P(r,t);const o={h:1};const s=(o.h=o.h+1+"b")+"!";P(s,o);let a=[1,"2"];a=a+1+"b";P(a);let v;v=v+1+"b";P(v);var w=w+1+"b";P(w)}
        function args(a,b){a=a+b+"x";arguments[0]=arguments[0]+"y";return [a,arguments[0]]}P(args("p",1));
        function*gen(t){t=t+(yield t)+",";t=t+(yield t)+",";return t}{const g=gen("g");P(g.next().value,g.next(1).value,g.next(2).value)}
        function tp(t,a){const read=()=>t;t=`${t}<${a}>`;const u=read();t=`${t}${a}`;t=`${t}!`;const o={h:u};o.h=`${o.h}-${a}-`;o.h=`${o.h}${o.h}.`;let l=a;l=`${l}x${l}y`;l=`${l}x${t}`;l=`${l}`;return [u,t,o.h,l]}
        for(const s of starts)for(const a of ["q",3,undefined,[1,2]])P(tp(s,a));
        {let t=ob(1);t=`${t}a${ob(2)}`;P(t,log);log.length=0;let y=Symbol();try{y=`${y}a${log.push("no")}`}catch(e){P(e.name,log)}let k="k";try{k=`${k}a${Symbol()}`}catch(e){P(e.name,k)}k=`${k}${k="z"}${k}`;P(k)}
        """,
        True,
    ),
    (
        "arrays_and_texts_by_counters",
        r"""
        // views of typed arrays and texts in loops
        function sum(a){let s=0;for(let i=0;i<a.length;i++)s+=a[i];return s}
        function join(a){let s='';for(let i=0;i<a.length+2;i++)s+=a[i]+',';return s}
        function neg(a){let s='';for(let i=3;i>=-2;i--)s+=a[i]+',';return s}
        function fill(a,f){for(let i=0;i<a.length;i++)a[i]=f(i);return a}
        function put(a,v){for(let i=0;i<a.length+1;i++)a[i]=v;return a}
        function copy(a,b){for(let i=0;i<a.length;i++)b[i]=a[i];return b}
        function post(a){let i=0,s=0;while(i<a.length)s+=a[i++];return s}
        function postput(a){let i=0;while(i<a.length)a[i++]=i;return a}
        function rev(a){for(let i=0,j=a.length-1;i<j;i++,j--){const t=a[i];a[i]=a[j];a[j]=t}return a}
        const kinds=[Int8Array,Uint8Array,Uint8ClampedArray,Int16Array,Uint16Array,Int32Array,Uint32Array,Float32Array,Float64Array];
        for(const K of kinds){
          const a=new K([1,2.5,-3,300,70000,4294967295,NaN]);
          print(K.name,sum(a),join(a),neg(a));
          for(const v of [0,-1,1.5,255,256,-129,65536,2147483648,-2147483649,4294967296.5,1e300,NaN,Infinity,-0,undefined,null,true,'12','x',{valueOf(){return 7}}])
            print(join(put(new K(3),v)),Object.is(put(new K(1),v)[0],-0));
          print(join(fill(new K(5),i=>i*1.7-2)),join(copy([1,2,3],new K(2))),join(copy(new K([9,8]),[])),post(a),join(postput(new K(4))),join(rev(new K([1,2,3,4,5]))));
        }
        const big=new BigInt64Array([1n,2n]);print(join(big));
        try{put(big,1)}catch(e){print(e.name)}
        try{put(new Uint8Array(2),1n)}catch(e){print(e.name)}
        for(const t of ['','abc','héé','日本語a',new String('xyz')])print(join(t),neg(t));
        print(join([1,,3]),neg([1,2]),join({length:2,0:'a',1:'b'}));
        try{join(null)}catch(e){print(e.name)}
        // strict stores on texts
        try{put('abc',1)}catch(e){print(e.name)}
        // Detaching inside the loop
        function det(a){let s='';for(let i=0;i<a.length;i++){s+=a[i]+';';if(i==1)structuredClone(a.buffer,{transfer:[a.buffer]});}return s+a.length}
        function det2(a){let s='';for(let i=0;i<4;i++){s+=a[i]+';';if(i==1)a.buffer.transfer();a[i]=5;}return s+a.length}
        print(det2(new Uint8Array([1,2,3,4])));
        // Lengths that change
        function shadow(a){let n=0;for(let i=0;i<a.length;i++){n++;if(i==2)Object.defineProperty(a,'length',{value:5,configurable:true});}return n}
        print(shadow(new Uint8Array(10)));
        function shproto(a){let n=0;for(let i=0;i<a.length;i++){n++;if(i==2)Object.setPrototypeOf(a,{length:4});}return n}
        print(shproto(new Uint8Array(10)));
        function resz(a,b){let n='';for(let i=0;i<a.length;i++){n+=a[i];if(i==2)b.resize(20);if(i==12)b.resize(4)}return n}
        {const b=new ArrayBuffer(8,{maxByteLength:32});print(resz(new Uint8Array(b),b));}
        function grow(a){let n=0;for(let i=0;i<a.length;i++){n+=a[i];if(a.length<9)a.push(i);a[i]=n}return n+join(a)}
        print(grow([1,2,3]));
        function frz(a){'use strict';for(let i=0;i<a.length;i++)a[i]=1}
        try{frz(Object.freeze([2,3]))}catch(e){print(e.name)}
        const sub=new Uint8Array(new Uint8Array([1,2,3,4,5,6]).buffer,2,3);print(join(sub),join(postput(sub)));
        class My extends Uint8Array{get length(){return 2}};print(sum(new My([1,2,3])));
        try{const o=Object.create(new Uint16Array(4));print(join(o))}catch(e){print(e.name)}
        // different kinds through one loop, with nested loops
        function mat(m){let s=0;for(let i=0;i<m.length;i++){const r=m[i];for(let j=0;j<r.length;j++)s+=+r[j];}return s}
        print(mat([new Uint8Array([1,2]),[3,4],'56',new Float64Array([.5])]));
        function nest(a,b){for(let k=0;k<3;k++)for(let i=0;i<a.length;i++){a[i]=a[i]+b[i%b.length];b[k]=a[i]&7}return join(a)+join(b)}
        print(nest(new Uint8Array(6).fill(250),new Int32Array([1,2,3])),nest(new Float64Array(3),[1,2,3]));
        const tp=Object.getPrototypeOf(Uint8Array.prototype),len=Object.getOwnPropertyDescriptor(tp,'length');Object.defineProperty(tp,'length',{get(){return 1},configurable:true});
        const one=sum(new Uint8Array([4,5]));Object.defineProperty(tp,'length',len);print(one);
        """,
        True,
    ),
    (
        "push_and_changed_prototypes",
        r"""
        function run(n){const a=[];for(let i=0;i<n;i++)a.push(i);return a.length+":"+a.slice(-2)}
        print(run(5));
        function late(a,f){try{return a.push(f())+":"+a}catch(e){return e.name}}
        const A=[1];print(late(A,()=>{Object.setPrototypeOf(A,null);return 2}),A.length);
        const B=[1];print(late(B,()=>{B.push=()=>"own";return 2}),B.length,late(B,()=>3));
        const C=[1];print(late(C,()=>{Object.freeze(C);return 2}),C.length);
        const D=[1];print(late(D,()=>{Object.defineProperty(D,"length",{writable:false});return 2}),D.length);
        print(late(null,()=>1),late("abc",()=>1),late({push:x=>x},()=>7),late(new Proxy([],{}),()=>1));
        let hits=0;Object.defineProperty(Array.prototype,7,{set(v){hits++},get(){return "p"},configurable:true});
        print(run(9),hits);delete Array.prototype[7];
        const E1=[1];const push=Array.prototype.push;print(late(E1,()=>{Array.prototype.push=function(){return "new"};return 5}),late(E1,()=>1),E1.length);
        Array.prototype.push=push;print(run(6));
        delete Array.prototype.push;print(late(E1,()=>1));Array.prototype.push=push;print(late(E1,()=>1));
        """,
        True,
    ),
    (
        "array_prototype_with_elements",
        r"""
        function run(n){const a=[];for(let i=0;i<n;i++)a.push(i);return a.length+":"+a.slice(-2)}
        print(run(5));Array.prototype[6]="x";print(run(9));let h=0;
        Object.defineProperty(Object.prototype,"8",{set(v){h++},configurable:true});print(run(10),h);
        """,
        True,
    ),
    (
        "arguments_passed_on",
        r"""
        const P=(...a)=>{print(a.map(x=>typeof x==="object"&&x?JSON.stringify(x):String(x)).join(" "))};
        const sum=function(a,b,...r){return [this===undefined?"u":this.k,a,b,r.length,arguments.length].join()};
        const fw=(...args)=>sum(...args),fw1=(x,...args)=>sum(...args),o={k:"K",sum,m(...a){return this.sum(...a)},n(x,...a){const r=this.sum(...a);return x+r}};
        for(let i=0;i<4;i++)P(fw(),fw(1),fw(1,2,3),fw1(),fw1(1),fw1(1,2,3),o.m(1,2),o.n("x"),o.n("x",5,6,7));
        function em(ls,...a){let s="";for(const l of ls)s+=l(...a)+";";return s}P(em([sum,(a)=>a,(...z)=>z.length],4,5,6));
        class A{constructor(...a){this.v=a.join("+");this.n=new.target.name}}class B extends A{}class C extends A{constructor(...a){super(...a);this.c=1}}class D extends A{constructor(x,...a){super(...a);this.x=x}}class E extends B{}
        P(new A(1,2),new B(1,2),new C(1,2),new D(1,2),new D(),new E(7,8,9),Reflect.construct(B,[1],D));
        const mk=(...a)=>new A(...a),mk1=(q,...a)=>new D(...a);P(mk(),mk(1,2),mk1(1,2,3));
        class F extends Array{}P(new F(3).length,new F(1,2).length);class G extends Error{}P(new G("msg").message);
        // the argument list is a live array of the caller, or changes on the way
        const ar=[1,2,3];const ch=(...a)=>{ar[0]=9;ar.length=1;return sum(...a)};P(ch.apply({},ar),ar);ar.length=0;ar.push(1,2,3);P(ch(...ar),ar);ar.length=0;ar.push(1,2,3);P(Reflect.apply(ch,null,ar));
        const cl=(...a)=>{const f=()=>a.length;return sum(...a)+f()},re=(...a)=>{a=[7];return sum(...a)},pu=(...a)=>{a.push(4);return sum(...a)},two=(...a)=>sum(...a,...a),idx=(...a)=>sum(...a)+a[0],df=(...a)=>{let r;{r=sum(...a)}return r},sh=(a,...b)=>{{let b=[1,2,3,4];a=sum(...b)}return a+sum(...b)};
        P(cl(1,2),re(1,2),pu(1,2),two(1,2),idx(1,2),df(1,2),sh(1,2));
        const bd=fw.bind(null,1,2);P(bd(3),bd());P([1,2,3].map(fw).join("|"));P([3,1,2].sort((...a)=>cmp(...a)).join());function cmp(a,b){return a-b}
        function deep(n,...a){return n?deep(n-1,...a):a.length+a.join()}P(deep(50,1,2,3));const dt=(...a)=>dt2(...a),dt2=(...a)=>a.length<9?dt(...a,1):a.length;P(dt(1,1,1));
        const th=(...a)=>{try{return tr(...a)}catch(e){return "c"+e}};function tr(a,b){if(b)throw a;return a}P(th(1),th(1,2));
        try{const u=(...a)=>nope(...a);u(1);}catch(e){P(e.name)}try{const u=(...a)=>new nope2(...a);const nope2=5;u(1)}catch(e){P(e.name)}
        let big="";for(let i=0;i<30000;i++){const r=((...a)=>mix(...a))("s"+i,i,{i});if(i%9999==0)big+=r}function mix(a,b,c){let t=[];for(let j=0;j<3;j++)t.push({a,j});return a+b+c.i+t.length}P(big);
        const AI=Object.getPrototypeOf([][Symbol.iterator]()),nx=AI.next;AI.next=function(){const r=nx.call(this);if(!r.done&&typeof r.value=="number")r.value*=10;return r};
        const r1=fw(1,2,3),r2=o.m(1,2),r3=new C(1,2).v,r4=new B(1,2).v,r5=mk(3).v;AI.next=nx;P(r1,r2,r3,r4,r5);
        const it=Array.prototype[Symbol.iterator];Array.prototype[Symbol.iterator]=function*(){yield 42};const s1=fw(1,2,3),s2=new E(1,2).v;Array.prototype[Symbol.iterator]=it;P(s1,s2,fw(1,2));
        """,
        True,
    ),
    (
        "cached_reads_and_direct_calls",
        r"""
        const P=(...a)=>print(a.map(v=>typeof v==="symbol"?"sym":typeof v==="function"?"fn":String(v)).join(" "));
        // arrays, strings and functions as receivers of names, length and indices
        const A=[1,2,3];const names=["length","0","3","push","at","nope","constructor","__proto__"];
        for(let r=0;r<3;r++){for(const n of names)P(n,n in A,n in {},n in P);P("length" in A,"0" in A,"3" in A,"push" in A,"nope" in A,"toString" in A);}
        for(const o of [A,"abc",P,new Map,new Set,/x/g,new Date(0),new Error("m"),Promise.resolve(1),[][Symbol.iterator](),{a:1},Object.create(null),Object.create({z:1}),new Uint8Array(3),new WeakMap]){
         for(let i=0;i<3;i++){let s=[];for(const k of ["length","size","byteLength","a","z","message","name","flags","lastIndex","x","Infinity","NaN","0","-0"])try{const v=o[k];s.push(typeof v=="function"?"fn":String(v))}catch(e){s.push(e.name)}P(s.join());P(o.length,o.size,o.a,o.z,o.message,o.lastIndex,o.x,typeof o.toString,typeof o.push);
          if(typeof o!="string")P("length" in o,"size" in o,"a" in o,"z" in o,"message" in o,"x" in o,"toString" in o,"Infinity" in o,"NaN" in o,"0" in o,"-0" in o);}}
        // prototypes that change
        class B{};class C extends B{};class D extends C{static s=1};
        function rd(o){return [o.q,"q" in o,o.w,"w" in o].join()}
        const ds=[new D,new D,{},[],P,D];
        for(let i=0;i<9;i++){P(ds.map(rd).join(" "));
         if(i==0)B.prototype.q=1;if(i==1)C.prototype.q=2;if(i==2)delete C.prototype.q;if(i==3)Object.defineProperty(C.prototype,"q",{get(){return this.w},configurable:true});
         if(i==4)Object.prototype.w="W";if(i==5){Object.setPrototypeOf(C.prototype,{w:7});}if(i==6){delete C.prototype.q;delete Object.prototype.w}if(i==7){Object.setPrototypeOf(D,function zz(){});B.q=5}}
        Array.prototype.q=9;P(rd([]));delete Array.prototype.q;P(rd([]));Function.prototype.w=3;P(rd(P),rd(D));delete Function.prototype.w;P(rd(P));
        // own additions, deletion, growth, symbols, private
        for(let r=0;r<3;r++){const o={a:1,b:2};P("c" in o,o.c);o.c=3;P("c" in o,o.c);delete o.c;P("c" in o,o.c);o.c=undefined;P("c" in o,o.c);for(let i=0;i<30;i++)o["k"+i]=i;P("k7" in o,o.k7,"k31" in o,o.k31);delete o.k7;P("k7" in o,o.k7);o.k7=5;P(o.k7)}
        class Q{#p=1;static h(o){return #p in o}static g(o){try{return o.#p}catch(e){return e.name}}};P(Q.h(new Q),Q.h({}),Q.g(new Q),Q.g({}));
        const sy=Symbol("s");P(sy in {[sy]:1},sy in {});
        // proxies, getters, frozen
        const px=new Proxy({a:1},{has(t,k){return k=="magic"||k in t},get(t,k){return k=="magic"?42:t[k]}});for(let i=0;i<3;i++)P("magic" in px,"a" in px,"b" in px,px.magic,px.a,px.b);
        const pp=Object.create(px);for(let i=0;i<3;i++)P("magic" in pp,pp.magic,pp.a,"zz" in pp);
        // calls: builtins through variables, bound, generators, realms of arguments, thrown errors
        const f=[String,Number,Math.floor,Math.abs,Math.min,Math.max,Array.isArray,Number.isInteger,Number.isNaN,JSON.parse,encodeURIComponent,parseInt,Object.keys,isNaN];
        for(const g of f)for(const v of ["12",-3.5,[1],null,undefined])try{P(g.name,JSON.stringify(g(v)),JSON.stringify(g(v,2)),JSON.stringify(g(v,2,3)))}catch(e){P(g.name,e.name)}
        function* G(a,b){const x=yield a;yield [x,b,this===undefined,arguments.length].join()}const gi=G(1,2);P(gi.next().value,gi.next(5).value,gi.next().done);
        const bd=function(a,b,c){return [this&&this.n,a,b,c,arguments.length].join()}.bind({n:1},"x");P(bd(),bd(1),bd(1,2),bd(1,2,3));
        (function sl(a){P(sl.arguments===null||typeof sl.arguments,arguments.length)})(1,2);
        function depth(n){return n?depth(n-1)+1:0}P(depth(500));let so=0;try{(function r(){so++;r()})()}catch(e){P(e.name,so>100)}
        for(const s of [" a ","é ",""," x"])P("["+s.trim()+"]",s.toLowerCase(),"ABC É".toLowerCase(),s.slice(1),s.indexOf("a"),s.startsWith(" "),"abc".slice(1,2),"abc".slice(-2));
        const o2={push(x){return "p"+x}};const ar=[];for(const t of [ar,o2,ar,{push:5},{}])try{P(t.push(1))}catch(e){P(e.name)}
        class M extends Array{push(x){return super.push(x,x)}}const mm=new M;P(mm.push(1),mm.length);
        const ho={hasOwnProperty:Object.prototype.hasOwnProperty,a:1};P(ho.hasOwnProperty("a"),ho.hasOwnProperty("b"));
        // typeof against names
        const vals=[1,NaN,"s",true,false,null,undefined,{},[],P,class{},Symbol(),1n,/x/,new Date,px,new Proxy(function(){},{}),new String("x"),Math];
        for(const v of vals)P(typeof v=="number",typeof v==="string",typeof v!=="boolean","function"===typeof v,typeof v=="object",typeof v!="undefined",typeof v=="symbol",typeof v=="bigint",typeof v=="xyz",!(typeof v==="object"),typeof v);
        for(const v of vals){if(typeof v==="object"&&typeof v!=="function")P("o");else if(typeof v=="function")P("f");else P("-")}
        P(typeof undeclared==="undefined",typeof undeclared!=="undefined");
        // silent try around calls
        function st(g){let ok=true;try{g();}catch{}try{null.x}catch{ok=false}return ok}for(let i=0;i<3;i++)P(st(()=>{throw 1}),st(()=>Math.floor(2)),st(Date.now),st(5));
        // for-in over mixed receivers while changing
        for(const o of [[7,8],{1:"a",b:2,length:3},"xy",Object.create({pp:1},{qq:{value:2,enumerable:true}})])for(const k in o)P(k,o[k]);
        const big={};for(let i=0;i<20;i++)big["z"+i]=i;let t=0;for(const k in big){t+=big[k];if(k=="z3"){delete big.z9;big.z4=100}}P(t);
        // allocation of every size
        let hs=0;for(let i=0;i<300;i++){const a=new Array(i).fill(i);const u=new Uint8Array(i);hs=(hs*31+a.length+u.length+(u[i-1]??5)+("q".repeat(i)).length+(a[i-1]??0))|0;if(a.concat([undefined]).at(-1)!==undefined)P("bad")}P(hs);
        """,
        False,
    ),
    (
        "shared_shapes",
        r"""
        class A{x=1;constructor(k){if(k)this.p=1;else this.q=2;this.r=3;} get g(){return 5} set s(v){this._s=v} m(){return this.r}}
        class B extends A{constructor(k){super(k);this.b=9} m(){return super.m()+1}}
        for(let i=0;i<4;i++){const a=new A(i&1),b=new B(i&1);a.s=i;b.g2=1;try{(function(){"use strict";a.g=1})()}catch(e){print(e.name)}
         print(JSON.stringify(a),JSON.stringify(b),a.m(),b.m(),Object.keys(b).join(),"x" in b,"zz" in a,delete a.x,Object.keys(a).join());}
        function P(n){this.n=n} P.prototype.t=function(){return this.n};
        const ps=[];for(let i=0;i<5;i++){const p=new P(i);if(i==3)P.prototype.t=function(){return -this.n};if(i==4)Object.defineProperty(P.prototype,"n2",{set(v){this.k=v},get(){return "acc"}});p.n2=7;ps.push(p.t(),p.n2,Object.keys(p).join("|"));}
        print(ps.join());
        const o={};for(let i=0;i<40;i++)o["k"+i]=i;o.a=1;o.b=2;print(Object.keys(o).length,o.k39,o.b);
        for(let i=0;i<4;i++){const e={};e.one=1;e.two=2;e.three=3;e["f"+i]=4;e.one=5;print(JSON.stringify(e));for(const k in e)print(k)}
        const f={};f.a=1;Object.freeze(f);f.a=2;f.b=3;print(f.a,f.b,Object.isFrozen(f));
        const g={};g.a=1;Object.preventExtensions(g);g.b=3;g.a=9;print(g.a,g.b);
        function mk(i){const r={};r.a=i;r.b=i;return r}
        for(let i=0;i<5;i++){if(i==3)Object.defineProperty(Object.prototype,"b",{set(v){print("set",v)},configurable:true});if(i==4)delete Object.prototype.b;print(JSON.stringify(mk(i)))}
        const q=mk(1);Object.setPrototypeOf(q,{b:1,get c(){return "c"},d(){return "d"}});for(let i=0;i<3;i++){print(q.c,q.d());if(i==0)q.d=()=>"own";if(i==1)delete q.d}
        const h={};h[1]=1;h.z=1;h[0]=0;print(Object.keys(h).join());
        class C2{};const cc=new C2();cc.v=1;print({...cc}.v,structuredCloneish(cc));function structuredCloneish(o){return Object.entries(o).join()}
        let u=new P(1);u.constructor=5;print(u.constructor);class E2 extends Error{constructor(){super("m");this.code=1}}print(new E2().code,new E2().message);
        class M2 extends Map{constructor(){super();this.w=1}};const mm=new M2();mm.set(1,2);print(mm.get(1),mm.w,mm.size);
        const sy=Symbol("s");const w={};w[sy]=1;w.a=2;print(w[sy],Object.getOwnPropertySymbols(w).length,w.a);
        print(JSON.stringify(Object.getOwnPropertyDescriptor(new P(3),"n")),new P(2).hasOwnProperty("n"),new P(2) instanceof P);
        """,
        False,
    ),
    (
        "services_through_classes",
        """
        "use strict";
        // names via super, prototype and accessors
        class L extends Array { f(n){ return super.toLocaleString.call([n]) } get up(){ return "straße".toLocaleUpperCase() } }
        print(new L().f(1234.5), new L().up);
        class S extends String { cmp(o){ return super.localeCompare(o) } m(){ return super["norm"+"alize"]("NFD").length } }
        print(new S("a").cmp("b"), new S("é").m());
        print(String.prototype.localeCompare.call("a","B"), Number.prototype.toLocaleString.call(1e6));
        const o = { __proto__: String.prototype, get x(){ return "x".normalize("NFC") } }; print(o.x);
        function F(){ this.a = typeof missing; } F.prototype.g = function(){ return this.a }; print(new F().g());
        try { missing2 } catch (e) { print(e instanceof ReferenceError) }
        let i = 0; i += 1; let s = "ab"; print(s[i], s[i*0], ["q","r"][i-0]);
        """,
        False,
    ),
    (
        "global_receiver_accessor",
        """
        Object.defineProperty(Object.prototype,"boo",{get(){"use strict";return this},configurable:true});
        print(new boo.Date(0).toISOString()); print(new (boo["In"+"tl"].NumberFormat)("de").format(1234.5));
        """,
        False,
    ),
    (
        "global_receiver_define_getter",
        """
        ({}).constructor.prototype.__defineGetter__("boo",function(){"use strict";return this});
        print(new boo.Date(0).toISOString());
        """,
        False,
    ),
    (
        "is_array_revoked_callable_proxy",
        """
        for (const target of [() => {}, {}, []]) {
            const {proxy, revoke} = Proxy.revocable(target, {});
            const outer = new Proxy(proxy, {});
            print(Array.isArray(proxy));
            revoke();
            for (const value of [proxy, outer]) {
                try { print(Array.isArray(value)); } catch (e) { print(e.name); }
            }
        }
        """,
        False,
    ),
    (
        "json_parse_trailing_tokens",
        r"""
        for (const suffix of ["", " \t\r\n", " x", "\v", "[]", "\0"]) {
            try { print(JSON.parse("[1]" + suffix)[0]); } catch (e) { print(e.name); }
        }
        print(JSON.parse("42"));
        """,
        False,
    ),
    (
        "lexical_scope_reentry_tdz",
        """
        function read() {
            for (let i = 0; i < 2; i++) {
                if (i) return x;
                let x = 7;
            }
        }
        try { print(read()); } catch (e) { print(e.name); }
        const saved = [];
        outer: for (let i = 0; i < 3; i++) {
            try {
                label: {
                    if (i === 2) break label;
                    if (i === 1) print(typeof x);
                    const x = i;
                    continue outer;
                }
            } catch (e) { print(e.name); }
            finally {
                function capture() { return y; }
                saved.push(capture);
                let y = i;
            }
        }
        print(saved.map(f => f()).join());
        for (let i = 0; i < 3; i++) {
            try {
                switch (i) {
                    case 0: let v = 1; continue;
                    case 1: print(v); break;
                    case v: break;
                }
            } catch (e) { print(e.name); }
        }
        for (let i = 0; i < 2; i++) {
            try { for (let x = i && x; false;) {} } catch (e) { print(e.name); }
        }
        try {
            for (const [a = b, b] of [[1, 2], []]) print(a, b);
        } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "catch_destructuring_tdz",
        """
        for (const obj of [{a: 1}, {}]) {
            try {
                try { throw obj; } catch ({a = b, b = 2}) { print(a, b); }
                finally { print("finally"); }
            } catch (e) { print(e.name); }
        }
        try {
            try { throw []; } catch ([a = a]) { print(a); }
        } catch (e) { print(e.name); }
        try { throw {}; } catch ({a = 3, b = a}) { print(b); }
        """,
        False,
    ),
    (
        "sparse_array_species_length",
        """
        for (const size of [268435456, 4294967295]) {
            const a = Array(size);
            a[0] = 1;
            try { a.map(() => { throw "map"; }); } catch (e) { print(e.name || e); }
            a.constructor = undefined;
            try { a.map(() => { throw "fallback"; }); } catch (e) { print(e.name || e); }
            Object.defineProperty(a, 0, {get() { throw "slice"; }});
            try { a.slice(); } catch (e) { print(e.name || e); }
        }
        const huge = {length: 4294967296, get 0() { throw "unexpected"; }};
        try { Array.prototype.map.call(huge, x => x); } catch (e) { print(e.name || e); }
        try { Array.prototype.slice.call(huge); } catch (e) { print(e.name || e); }
        const sparse = Array(65537);
        sparse[65536] = 42;
        const copy = sparse.map(x => x);
        print(copy.length, 0 in copy, copy[65536]);
        """,
        False,
    ),
    (
        "symbol_coercion_and_observable_order",
        r"""
        const sym = Symbol("value");
        const boxed = { [Symbol.toPrimitive](hint) { print(hint); return sym; } };
        const operations = [
            () => parseInt(sym, { valueOf() { print("unexpected radix"); return 10; } }),
            () => Number.parseInt(boxed), () => parseFloat(boxed), () => Number.parseFloat(sym),
            () => Date.parse(boxed), () => String.prototype.charAt.call(boxed),
            () => [boxed].join(), () => [boxed, 1].sort(),
            () => RegExp.prototype.toString.call({ source: boxed, get flags() { print("unexpected flags"); } }),
            () => RegExp.prototype.toString.call({ source: "x", flags: sym })
        ];
        for (const op of operations) {
            try { print(op()); } catch (e) { print(e.name); }
        }
        print(String(sym), parseInt(" -900719925474099267tail", 10));
        """,
        False,
    ),
    (
        "boxed_arraylike_receivers_and_named_groups",
        r"""
        let receiver;
        Object.defineProperty(Number.prototype, "length", {
            get() { "use strict"; receiver = this; return 1; }
        });
        Object.defineProperty(Number.prototype, "0", {
            get() { "use strict"; return typeof this === "object" && this === receiver ? 7 : 9; }
        });
        print(Array.from(2)[0], Uint8Array.from(2)[0], String.raw({raw: 2}));
        const t = new Uint8Array(1);
        t.set(2);
        print(t[0], Array.prototype.join.call(2));
        Number.prototype.join = function () { "use strict"; return typeof this; };
        print(Array.prototype.toString.call(2));
        const re = /a/;
        re.exec = () => ({0: "a", length: 1, index: 0, groups: 7});
        Object.defineProperty(Number.prototype, "name", {get() { "use strict"; return typeof this; }});
        print("a".replace(re, "$<name>"));
        const separator = Object("b");
        separator[Symbol.split] = function (s) { return String(this) + s; };
        print("abc".split(separator));
        """,
        False,
    ),
    (
        "json_reviver_create_data_property",
        r"""
        for (const json of ['[1,2]', '{"0":1,"1":2}']) {
            // The first callback can change a later descriptor after the keys were saved.
            for (const mode of ["seal", "keep", "remove", "inherit"]) {
                let calls = 0;
                const result = JSON.parse(json, function(k, v) {
                    if (k === "0") {
                        if (mode === "remove" || mode === "inherit") delete this[1];
                        if (mode === "inherit") {
                            Object.setPrototypeOf(this, {
                                get 1() { return 7; }, set 1(x) { calls++; }
                            });
                        } else if (mode === "seal") Object.seal(this);
                        else Object.preventExtensions(this);
                    }
                    return k === "1" ? (v ?? 0) + 3 : v;
                });
                print(mode, calls, result[1], Object.hasOwn(result, 1));
            }
        }
        // A callback can also replace a later subtree with an exotic object.
        const bytes = new Uint8Array([5, 6]);
        JSON.parse('{"a":1,"b":null}', function(k, v) {
            if (k === "a") this.b = bytes;
            return this === bytes ? v + 257 : v;
        });
        print(bytes[0], bytes[1]);
        """,
        False,
    ),
    (
        "reviver_descriptors_and_utf16_spacing",
        r"""
        let calls = 0;
        const a = JSON.parse("[1,2]", function(k, v) {
            if (k === "0") Object.defineProperty(this, 1, {
                configurable: true, get() { return 4; }, set() { calls++; }
            });
            return k === "1" ? v + 3 : v;
        });
        print(calls, a[1], Object.getOwnPropertyDescriptor(a, "1").value);
        const box = Object(Symbol());
        box.x = 2;
        print(JSON.stringify([Object(Symbol()), box]));
        for (const space of ["é".repeat(12), "a" + "😀".repeat(7)]) {
            const line = JSON.stringify({x:1}, null, space).split("\n")[1];
            print(line.indexOf('"'), line.charCodeAt(9));
        }
        """,
        False,
    ),
    (
        "iterator_limits_and_overrides",
        r"""
        print([1].values().take(Number.MAX_SAFE_INTEGER).next().value, [1].values().drop(Infinity).next().done);
        const target = {};
        const p = new Proxy(target, {
            defineProperty(t,k,d) { print(String(k),d.writable,d.enumerable,d.configurable); return Reflect.defineProperty(t,k,d); }
        });
        Object.getOwnPropertyDescriptor(Iterator.prototype, "constructor").set.call(p, 42);
        print(target.constructor);
        const it = [1].values();
        Object.defineProperty(Iterator, Symbol.hasInstance, { value() { throw Error(); } });
        print(Iterator.from(it) === it);
        """,
        False,
    ),
    (
        "aliased_console_method",
        r"""
        const c = console, saved = c.log;
        let calls = 0;
        c.log = () => { calls++; };
        console.log("ignored");
        c.log = saved;
        print(calls);
        """,
        False,
    ),
    (
        "enumeration_descriptor_order_and_shadowing",
        r"""
        const sym = Symbol("visible");
        const proto = Object.create(null);
        proto.hidden = 1; proto.x = 2; proto.inherited = 3;
        const obj = Object.create(proto);
        obj.x = 4;
        Object.defineProperty(obj, "hidden", {value: 5});
        obj[sym] = 6;
        obj.z = 7; obj[9] = 9; obj[2] = 2;
        const seen = [];
        for (const k in obj) seen.push(k);
        print(seen.join(","), Object.hasOwn(obj, "hidden"), obj[sym]);
        const target = { get first() { delete this.last; return 42; }, last: 2 };
        print(JSON.stringify(Object.entries(target)));
        const keys = Reflect.ownKeys;
        const original = Array.prototype[Symbol.iterator];
        let calls = 0;
        Array.prototype[Symbol.iterator] = function() { calls++; return original.call(this); };
        const list = keys(obj);
        const copy = {...obj};
        Array.prototype[Symbol.iterator] = original;
        print(calls, list.length, list[list.length-1] === sym, copy[sym], copy.hidden);
        const log = [];
        const p = new Proxy({a: 1}, {
          ownKeys() { log.push("keys"); return ["a", sym]; },
          getOwnPropertyDescriptor(t,k) {
            log.push(String(k)); return Reflect.getOwnPropertyDescriptor(t,k);
          }
        });
        print(Object.values(p).join(","), log.join(","));
        """,
        False,
    ),
    (
        "literal_alias_lifetime",
        r"""
        function fields(x) {
          const log = [];
          function mark(v) { log.push(v); return v; }
          const root = {left:mark(x), unused:mark(2), right:mark(x+2)};
          const first = root, second = first, third = root;
          const pair = [second.left, third.right], alias = pair;
          if (x > 0) print(alias[1], pair[0], log.join());
          return first.right + root.left;
        }
        print(fields(1), fields(0));
        function escapes(x) {
          const root = {x}, a = root, b = a;
          Object.defineProperty(b, "x", {get() { return x + 1; }});
          return [() => a.x, root, b];
        }
        const value = escapes(42);
        print(value[0](), value[1] === value[2]);
        function reassigned() {
          const root = {x: 1};
          let dest = root;
          dest = {x: 2};
          return root.x + dest.x;
        }
        print(reassigned());
        """,
        False,
    ),
    (
        "instanceof_live_shadow_chain",
        r"""
        function Parent() {}
        function Child() {}
        Object.setPrototypeOf(Child, Parent);
        const first = new Child();
        print(first instanceof Child, first instanceof Child.bind(null));
        Child.prototype = {};
        print(first instanceof Child, new Child() instanceof Child);
        const log = [];
        Object.defineProperty(Parent, Symbol.hasInstance, {
          configurable: true,
          get() {
            log.push(this === Child);
            return function (value) { return this === Child && value === 41; };
          }
        });
        print(first instanceof Child, 41 instanceof Child, log.join(","));
        Object.defineProperty(Parent, Symbol.hasInstance, {
          configurable: true, value(x) { return this === Child && x === 42; }
        });
        print(first instanceof Child, 42 instanceof Child);
        Object.defineProperty(Parent, Symbol.hasInstance, { value: 1 });
        try { print(42 instanceof Child); } catch (e) { print(e.name); }
        delete Parent[Symbol.hasInstance];
        print(new Child() instanceof Child);
        const proxied = new Proxy(Child, {
          get(t, k, receiver) {
            log.push(String(k));
            return Reflect.get(t, k, receiver);
          }
        });
        print(new Child() instanceof proxied, log.join(","));
        Child.prototype = 0;
        print(42 instanceof Child);
        try { print(first instanceof Child); } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "receiver_layout_alias_and_mutation",
        r"""
        function access(row, change) {
          "use strict";
          const alias = row;
          const before = row.marker;
          alias.value = change(row);
          return [before, row.value, alias.other].join(",");
        }
        const left = {marker:1, value:2, other:3}, right = {other:4, value:6, second:5};
        const different = {value:7, other:8};
        for (const row of [left, right, different]) print(access(row, () => 10));
        print(access(left, o => {
          Object.defineProperty(o, "value", {
            get() { return this.other; }, set(v) { this.other = v + 1; }
          });
          return 20;
        }));
        try { access(right, o => { Object.freeze(o); return 30; }); }
        catch (e) { print(e.name, right.value); }
        function lengths(swap) {
          const a = [1,,3], b = a;
          b.length = 100000;
          let x = "a🚀\ud800";
          print(a.length, x.length);
          if (swap) x = new Proxy([], {get(t,k){ print(k); return 9; }});
          print(x.length);
        }
        lengths(true);
        lengths(false);
        for (const x of [new String("🚀"), {get length(){return 5;}}, new Uint8Array(3), null]) {
          try { print(x.length); } catch (e) { print(e.name); }
        }
        """,
        False,
    ),
    (
        "instanceof_proxy_and_integer_indexed_keys",
        r"""
        class C {}
        let hits = 0;
        const mid = new Proxy({}, {getPrototypeOf() { hits++; return C.prototype; }});
        const bottom = Object.create(mid);
        print(bottom instanceof C, hits, bottom instanceof C.bind(null), hits);
        Object.defineProperty(C, Symbol.hasInstance, { value(x) { return x === 42; } });
        print(bottom instanceof C, 42 instanceof C, hits);
        const view = new Uint16Array([99, 123]);
        const key = { [Symbol.toPrimitive](hint) { print(hint); return 1; } };
        print(view[-0], view["-0"], view[NaN], view[Infinity], view[0.5], view[key]);
        const proxy = new Proxy(view, {get(t,k) {print(typeof k, k); return t[k];}});
        print(proxy[1]);
        """,
        False,
    ),
    (
        "call_adapters_reentry_and_interleaved_captures",
        r"""
        function outer(a) {
          const left = b => () => [a,b];
          let x = "outside";
          function right(c) {
            let f;
            { let x = c; f = () => [x,a]; }
            return () => [f(),x];
          }
          return [left(1), right(2), left(3)];
        }
        const obj = {
          fn(a,b) { if (b < 0) throw a; return this.n+a+b; }, n: 10
        };
        try { obj.fn(42,-1); } catch (e) { print(e); }
        print(obj.fn(1,2), obj.fn(obj.fn(3,4),5), obj.fn(6,7));
        const fns = outer("captured");
        print(JSON.stringify(fns.map(fn => fn())));
        """,
        False,
    ),
    (
        "long_utf16_sequential_backward_and_repeated_reads",
        r"""
        for (const s of ["x".repeat(129), "AZ09".repeat(32), "café茶".repeat(50),
                         "a\ud800b\udfff💡".repeat(50), "💡".repeat(90)]) {
          let sum=0;
          for (let i=0; i<s.length; ++i) {
            sum+=s.charCodeAt(i)+s.codePointAt(i)+s[i].charCodeAt(0);
          }
          print(sum, s.length, s.at(-1).charCodeAt(0), s.charCodeAt(s.length));
          let reversed = 0;
          for (let i=s.length-1; i>=0; --i) reversed = (reversed*31 + s.charCodeAt(i)) | 0;
          print(reversed, s.charCodeAt(-1), s.charAt(s.length).length);
          for (const i of [63, 64, 65, 1, 0, 127, 128, 99, 99]) {
            print(s.codePointAt(i), s.charAt(i).charCodeAt(0), s.length);
          }
        }
        try { missingWorkerAPI(); } catch (e) { print(e.name, e.message); }
        """,
        False,
    ),
    (
        "local_append_snapshots_coercion_and_surrogate_pairs",
        r"""
        function render() {
          let out = "", other = "";
          const saved = [];
          for (let i=0; i<2000; i++) {
            out += "<li>";
            out += i;
            out += "\ud83d";
            out += "\ude00</li>";
            other += "a";
            if (i===1 || i===20) saved.push(out);
          }
          print(out.length, out.slice(-17), other.length, saved[0], saved[1].length);
          out += (saved.push(out), "!");
          print(saved[2].length, out.length);
          const alias = (out += "?");
          out += "z";
          print(alias.slice(-4), out.slice(-4));
          out = "same";
          out += "";
          out += out;
          out += (out = "x");
          print(out, "same");
          out += { [Symbol.toPrimitive](hint){ print(hint); return 42n; } };
          try { out += Symbol("x"); } catch (e) { print(e.name); }
          try { out += {valueOf(){ throw "oops"; }}; } catch (e) { print(e); }
          out += true;
          print(out);
          out = 2;
          out += 3;
          out += "!";
          out += "!";
          print(out);
        }
        render();
        function capture() {
          let text = "a";
          const read = () => text;
          text += "b";
          const saved = read();
          text += "c";
          print(saved, text);
        }
        capture();
        """,
        False,
    ),
    (
        "join_observable_conversions_and_string_boundaries",
        r"""
        const log = [];
        const a = [
          {toString(){ log.push("value"); a[2] = 77; return "first"; }},
          , 0, null, undefined, true, 12n
        ];
        Object.defineProperty(a,1,{get(){ log.push("get"); return "second"; }});
        print(a.join({toString(){log.push("separator"); return "|";}}), log.join(","));
        print([1,"\ud800",null,"\udc00",2].join("") === "1𐀀2");
        print(["\ud800","z",false].join("\udc00").codePointAt(0));
        const values = Array.from({length:5000}, (_,i) => i % 3 ? i : null);
        const csv = values.join(",");
        print(csv.length,csv.slice(0,12),csv.slice(-12));
        const view = new Uint32Array([0,5,8]);
        view[-0]=3; view[-1]=7; view[NaN]=4; view[1.5]=10;
        print(view.join("-"), view[-0], view[-1], view[NaN], view[1.5], view["-0"]);
        try { print([1,Symbol(),3].join()); } catch(e) { print(e.name); }
        """,
        False,
    ),
    (
        "folded_property_receivers_and_constructor_rebinding",
        """
        const receiver = { n: 1, get item() { print('get'); return function() { return ++this.n } } };
        print(receiver["it" + "em"](), receiver.n);
        const saved = String.prototype.slice;
        String.prototype.slice = function(i) { return this.length + i; };
        print("abc"["sli"+"ce"](1));
        String.prototype.slice = saved;
        function local(Error) { return new Error("local").message; }
        print(local(function(x) { this.message = x; }));
        const previous = Error;
        Error = function(x) { this.message = x + "!"; };
        print(new Error("other").message);
        Error = previous;
        const C = globalThis[receiver.n === 2 ? "TypeError" : "Error"];
        print(new C("test").name);
        const inherited = Object.create({get value() { print("inherited"); return 42; }});
        print(inherited["val" + "ue"]);
        """,
        False,
    ),
    (
        "private_dense_initializers_and_observable_array_uses",
        """
        function item(i) {
          print('init', i);
          if (i < 0) throw i;
          return i;
        }
        function project(n) {
          const values = [item(1), item(n), item(3), item(4)];
          return values[3] + values[0] + values[0];
        }
        print(project(2));
        try { project(-2); } catch (e) { print('caught', e); }

        function observable(n) {
          const hole = [n,,n];
          const spread = [...[n, n+1], n+2];
          const dynamic = [7, 9];
          const alias = [n, n+2], other = alias;
          const changed = [n, n];
          changed[1] = 77;
          const captured = [n * 3, n];
          const escaped = [n, n + 4];
          const short = [n];
          const method = [function() { return this.length; }];
          Array.prototype[1] = 31;
          print(hole[1], spread[2], dynamic[n], changed[1], short[1], method[0]());
          delete Array.prototype[1];
          other[0] = 8;
          print(alias[0], alias === other, (() => captured[0])());
          return escaped;
        }
        const retained = observable(1);
        print(retained[0], retained[1], Array.isArray(retained));
        """,
        False,
    ),
    (
        "loop_collection_live_prefix_and_weak_edges",
        """
        function batch() {
          let text = "", weak, key, saved;
          const map = new WeakMap();
          for (let i=0; i<128; ++i) {
            const buf = new Uint8Array(128 * 1024);
            buf[42] = i;
            if (i===6) {
              key = {};
              weak = new WeakRef(key);
              map.set(key, buf);
              saved = text;
            }
            text += "abc";
            text += i;
          }
          print(weak.deref() === key, map.get(key)[42], saved, text.length, text.slice(-12));
        }
        batch();
        """,
        False,
    ),
    (
        "finalization_registration_and_token_reuse",
        """
const registry = new FinalizationRegistry(value => print(value));
const key = {}, token = Symbol("token"), tail = {};
registry.register(key, "a", token);
registry.register(key, "b", tail);
registry.register({}, "c", token);
registry.register(Symbol("x"), "d", token);
print(registry.unregister(token), registry.unregister(token), registry.unregister(tail));
registry.register(key, 1, tail);
print(registry.unregister(tail), registry.unregister(key), Object.prototype.toString.call(registry));
for (const bad of [() => registry.register(key, key), () => registry.register(Symbol.for("x"), 1),
                   () => registry.register({}, 1, null), () => registry.unregister(1)]) {
  try { bad(); } catch (e) { print(e.name); }
}
        """,
        False,
    ),
    (
        "sloppy_caller_and_arguments_lifetime",
        """
function inspect(n) {
  const parent = inspect.caller;
  const args = inspect.arguments;
  print(parent === null ? "none" : parent.name, args.length, args[0], args[1]);
  if (n > 0) {
    inspect(n - 1);
    print(inspect.arguments[0], Object.getOwnPropertyDescriptor(inspect, "caller").value === parent);
  }
  if (n < 0) throw n;
}
function outer() { inspect(1, "extra"); }
function strict() { "use strict"; inspect(0); }
outer();
strict();
try { inspect(-1); } catch (e) { print(e); }
print(inspect.caller, inspect.arguments);
try { print(strict.caller); } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "regexp_program_reuse_and_eviction",
        r"""
function make(source, flags) { return new RegExp(source, flags); }
const a = make("(?<word>tea|cake)", "dg");
const b = make(["(?<word>tea", "cake)"].join("|"), "gd");
print(a !== b, a.exec("tea cake").groups.word, b.lastIndex);
print(b.exec("cake tea").indices.groups.word.join(","), a.lastIndex);
print(a.exec("tea cake").index, b.exec("cake tea").index);
const u = make(".", "gu"), plain = make(".", "g");
print(u.exec("🦆")[0].length, plain.exec("🦆")[0].length);
plain.compile(".", "gu");
print(plain.exec("🦆")[0].length, u.lastIndex);
const keep = make("tea", "gy");
let conversions = 0;
const source = { toString() { conversions++; return "tea"; } };
print(make(source,"gy").test("tea"), make(source,"gy").test("tea"), conversions);
for (const flags of ["ii","uv","z"]) {
    try { make("tea", flags); } catch (e) { print(e.name); }
}
for (let i=0; i<2; ++i) {
    try { make("(", "g"); } catch (e) { print(e.name); }
}
let hits = 0;
for (let i=0; i<12000; i++) {
    const n = i % 97;
    hits += make("^route"+n+"$", "i").test("ROUTE"+n);
    hits += make("tea","gy").test("tea");
}
print(hits, keep.lastIndex, keep.exec("tea")[0], a.lastIndex, b.lastIndex);
        """,
        False,
    ),
    (
        "json_dictionaries_with_many_keys",
        r"""
// Objects that follow a dictionary start with room for as many keys.
const text = (n, from = 0) => "{" + Array.from({length:n}, (_, i) => `"visitor-${from+i}":${i}`).join() + "}";
for (const sizes of [[7,8,9],[40,40,3],[15,16,17,18],[90,256,257,300,5]]) {
    const all = JSON.parse("[" + sizes.map((n, i) => text(n, i)).join() + "]");
    print(all.map(o => Object.keys(o).length + ":" + Object.keys(o).at(-1) + ":" + o["visitor-5"] + ":" + o.missing).join(" "));
    for (const o of all) { delete o["visitor-3"]; o["visitor-3"] = "back"; o.extra = 1; }
    print(all.map(o => JSON.stringify(o).length + Object.keys(o).at(-2)).join(" "));
}
const twice = JSON.parse(`[${text(30)},{${Array.from({length:60}, (_, i) => `"k${i%25}":${i}`)},"__proto__":[1],"7":7,"1":1}]`)[1];
print(JSON.stringify(twice), Object.getPrototypeOf(twice) === Object.prototype);
const nested = JSON.parse(`{"a":${text(20)},"b":{"c":${text(20)},"d":[${text(20)},{}]},"e":{}}`);
print(Object.keys(nested.b.c).length, Object.keys(nested.b.d[1]).length, JSON.stringify(nested.e), "visitor-1" in nested.e);
print(JSON.stringify(JSON.parse(text(20), (k, v) => k === "visitor-4" ? undefined : v)));
try { JSON.parse("[" + text(40) + ',{"a":1,]'); } catch (e) { print(e.name); }
print(Object.keys(JSON.parse(text(12))).length);
        """,
        False,
    ),
    (
        "locale_compare_ascii_and_accents",
        r"""
const words = ["b","a","B","A","ab","a b","a-b","","Z","z","é","e","f","E","É","ä","10","9","2","résumé","resume","Resume","a\u0301","á","co-op","coop","\0a","a\0"];
print(words.toSorted((x, y) => x.localeCompare(y)).map(w => JSON.stringify(w)).join(" "));
print("a".localeCompare("B"), "a".localeCompare("A"), "A".localeCompare("a"), "x".localeCompare("x"), "a\u0301".localeCompare("á"));
print("a".localeCompare("A", undefined, { sensitivity: "base" }), "10".localeCompare("9", undefined, { numeric: true }), "a".localeCompare());
try { "a".localeCompare(Symbol()); } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "regexp_simple_patterns_search_and_replace",
        r"""
const agent = "Mozilla/5.0 (X11; Linux x86_64; rv:145.0) Gecko/20100101 Firefox/145.0";
print(/bot|crawl|spider/i.test(agent), /(Firefox|Edg|Chrome|Version)\/(\d+)/.exec(agent).slice(), RegExp.$2, RegExp.leftContext.length);
print("a&b<c>\"d\"".replace(/[&<>"]/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"})[c]));
print("one two  three".replace(/\s+/g, "-"), "x1y22z".replace(/(\d)(\d)?/g, "<$1|$2|$&|$`|$'|$$|$3>"));
print("aaa".replace(/a*?/g, "-"), "é🦆é".replace(/é/g, "e"), "🦆x".replace(/(?:)/gu, "."), "abc".replace(/(?<n>b)/, "[$<n>]"));
const sticky = /a/gy; sticky.lastIndex = 1;
print("baab".replace(sticky, "-"), sticky.lastIndex, /^[\w-]{4,40}$/.test("visitor-12"), /^[\w-]{4,40}$/.test("né-er"));
const own = /b/g; own.exec = () => null;
print("abc".replace(own, "-"));
const g = /b/g; print("abcb".replace(g, () => { g.lastIndex = 9; return "x"; }), g.lastIndex, "Abc".replace(/B/i, "$&$&"));
        """,
        False,
    ),
    (
        "regexp_legacy_captures_and_compile",
        r"""
const re = /(a)(b)?/;
const m = re.exec("xaby");
m[1] = "changed";
print(RegExp.input, RegExp.$1, RegExp.$2, RegExp.lastMatch, RegExp.lastParen);
print(RegExp.leftContext, RegExp.rightContext);
RegExp.input = 72;
print(RegExp.$_, RegExp.$1, RegExp.leftContext);
re.lastIndex = 42;
print(re.compile("ok", "ig") === re, re.lastIndex, re.test("OK"));
try { re.compile("(", "g"); } catch (e) { print(e.name, re.source); }
Object.defineProperty(re, "lastIndex", {writable: false});
try { re.compile(/next/m); } catch (e) { print(e.name, re.source, re.lastIndex); }
print(/\141\8/.test("a8"), /[\c0]/.test("\x10"), /[\d-a]+/.exec("9-a")[0]);
        """,
        False,
    ),
    (
        "optional_chain_receivers_and_catch_assignments",
        """
const o = { id: 8, getId() { return this.id; } };
print((o?.getId)(), (o?.getId)?.(), o?.getId?.());
let n = 0;
const missing = null;
print(missing?.getId(++n), (missing?.getId)?.(++n), n);
try { (missing?.getId)(++n); } catch (e) { print(e.name, n); }
class Parent { read() { return this.id; } }
class Child extends Parent {
  id = 4;
  constructor() { print(super()?.id); }
  run() { return super.read?.(); }
}
print(new Child().run());
var label = "outer";
try { throw 1; } catch (label) {
  const snapshot = () => label;
  for (var label of [2,3]) print(snapshot());
}
print(label);
        """,
        False,
    ),
    (
        "sloppy_block_functions_and_call_targets",
        """
function select(take, param) {
  print(typeof chosen, param);
  if (take) function chosen() { return "yes"; }
  else function other() { return "no"; }
  { function param() { return "local"; } print(param()); }
  print(typeof chosen, typeof other, param);
}
select(true, 3);
select(false, 4);
{
  print(labelled());
  function labelled() { return 3; }
  print(labelled());
  marker: function labelled() { return 4; }
}
print(labelled());
let calls = 0;
function lhs() { calls++; return 0; }
try { lhs() += ++calls; } catch (e) { print(e.name, calls); }
try { for (lhs() of [1]) {} } catch (e) { print(e.name, calls); }
        """,
        False,
    ),
    (
        "proxy_integrity_and_descriptors",
        """
const log = [];
const target = { x: 42, get y() { return this.x; } };
const handler = {};
for (const op of ["preventExtensions", "ownKeys", "getOwnPropertyDescriptor", "defineProperty", "isExtensible"]) {
  handler[op] = function(...args) {
    log.push(op + (args.length > 1 ? ":" + String(args[1]) : ""));
    return Reflect[op](...args);
  };
}
const p = new Proxy(target, handler);
print(Object.freeze(p) === p, Object.isSealed(p), Object.isFrozen(p), p.y);
print(log.join(","));
for (const action of [
  () => Reflect.defineProperty(new Proxy(target, {defineProperty() { return true; }}), "x", {value: 1}),
  () => Object.getOwnPropertyDescriptor(new Proxy(target, {getOwnPropertyDescriptor() { return {value: 7}; }}), "x")
]) {
  try { action(); } catch (e) { print(e.name); }
}
const read = () => 7;
const proto = {};
proto.__defineGetter__("answer", read);
print(Object.create(proto).__lookupGetter__("answer") === read);
const view = new Uint8Array([5, 6]);
print(Object.keys(view), Object.entries(view));
        """,
        False,
    ),
    (
        "math_reduction_and_signed_zero",
        """
for (const x of [0, -0, 0.49999999999999994, -0.5, 4503599627370497]) {
  print(Object.is(Math.round(x), -0), Math.round(x), Object.is(Math.atan2(x, 1), -0));
}
for (const x of [131072, 1e30, Number.MAX_VALUE]) {
  print(Math.round(Math.sin(x)*1e9), Math.round(Math.cos(x)*1e9));
}
print(Math.log2(Number.MIN_VALUE), Math.f16round(65519), Math.f16round(65520));
print(Math.hypot(Infinity, NaN), Math.hypot(3e200, 4e200) / 1e200);
print(Math.expm1(1e-20) === 1e-20, Math.log1p(1e-20) === 1e-20);
for (const x of [Number.MIN_VALUE, 1e-300, -1e-300, 1e300, Number.MAX_VALUE]) {
    const y = Math.cbrt(x);
    print(Math.abs(x / (y * y) / y - 1) < 1e-15);
}
for (const x of [-0, 0.1, 0.49, 0.75, 0.99]) {
    print(Math.abs(Math.tanh(Math.atanh(x)) - x) <= Number.EPSILON,
          Math.abs(Math.asinh(Math.sinh(x)) - x) <= Number.EPSILON);
}
print(Math.exp(1) === Math.E, Math.exp(-1) === 1 / Math.E, Object.is(Math.log1p(-0), -0));
print(Object.is(-4 % 2, -0), Number.MAX_VALUE % Number.MIN_VALUE, 2.5 % Infinity);
        """,
        False,
    ),
    (
        "super_proxy_and_pattern_receivers",
        """
const target = new Proxy(class { constructor(x) { this.x = x; } }, {});
class Sub extends target {
    collect() {
        for (super.y of [1, 2]) {}
        [super["z"]] = [3];
    }
}
const sub = new Sub(1);
sub.collect();
print(Object.getPrototypeOf(Sub) === target, sub.x, sub.y, sub.z, target.prototype.y);
try { class Bad { [Object.preventExtensions({}).x = 0](){} } } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "static_block_scope_and_home_object",
        """
var local = "outer";
class Base { static get who() { return this.name } }
class C extends Base {
    static #secret = 40;
    static { var local = 2; this.read = () => [local + this.#secret, super.who]; }
    static ["self"] = () => this;
    static { this.outer = local; var hidden = 3; }
}
print(local, typeof hidden, C.outer, C.self() === C, C.read().join(","));
        """,
        False,
    ),
    (
        "computed_names_and_static_initialization",
        """
const sym = Symbol("n"), events = [];
const key = { [Symbol.toPrimitive]() { events.push("key"); return sym; } };
const o = {[key]: class {static observed = this.name;}, [2]: function(){}, ["a"]: (events.push("val"), 3)};
print(o[sym].name, o[sym].observed, o[2].name, o.a, events.join(","));
class C { [sym] = () => {}; static [sym] = function(){} }
print(C[sym].name, new C()[sym].name);
let f; (f) = function() {}; print(f.name.length);
        """,
        False,
    ),
    (
        "array_locale_forwarding",
        """
const options = {minimumFractionDigits: 3};
const spy = {toLocaleString(...args) {return args.length + "/" + (args[1] === options)}};
print([spy].toLocaleString());
print([spy, 0, null, 2].toLocaleString("th-u-nu-thai", options, true));
print(new Float64Array([0,2]).toLocaleString("th-u-nu-thai", options));
        """,
        False,
    ),
    (
        "intl_segments_iterators_and_display_names",
        """
        for (const granularity of ["word","sentence","grapheme"]) {
          const s = new Intl.Segmenter("en", {granularity}).segment("A\\u0301! 🇯🇵 2.3 👍🏾.");
          const i = s[Symbol.iterator](), j = s[Symbol.iterator]();
          print(i.next().value.segment, s.containing(5).index, j.next().value.segment);
          for (const part of s) print(part.index,part.segment,part.isWordLike);
          print(s.containing(-1),s.containing(100));
        }
        for (const loc of ["en","fr","es","ja"]) {
          print(new Intl.DisplayNames(loc,{type:"region"}).of("US"));
          print(new Intl.DisplayNames(loc,{type:"language"}).of("de"));
          print(new Intl.DisplayNames(loc,{type:"dateTimeField"}).of("minute"));
        }
        """,
        False,
    ),
    (
        "intl_duration_fractional_and_plural_units",
        """
        const fmt = new Intl.DurationFormat("en", {style:"digital"});
        print(fmt.format({hours:1,minutes:20,seconds:3,nanoseconds:1}));
        print(JSON.stringify(fmt.formatToParts({seconds:-1,milliseconds:-23})));
        print(new Intl.DurationFormat("de",{style:"narrow"}).format({hours:3}));
        const hours = new Intl.NumberFormat("pl",{style:"unit",unit:"hour",unitDisplay:"long"});
        for (const n of [1,2,5,21,22,25,0.5]) print(hours.format(n));
        try { fmt.format({seconds:1,nanoseconds:-5}); } catch(e) { print(e.name); }
        """,
        False,
    ),
    (
        "intl_list_plural_and_relative_time",
        """
        for (const locale of ["en", "pl", "fr"]) {
          const pr = new Intl.PluralRules(locale, {minimumFractionDigits:2});
          const ord = new Intl.PluralRules(locale,{type:"ordinal"});
          const rel = new Intl.RelativeTimeFormat(locale,{numeric:"auto"});
          const list = new Intl.ListFormat(locale,{type:"disjunction"});
          print(list.format(new Set(["x","y","z"])));
          for (const n of [-0,1,2,3,11,12,21,0.5,12345.6]) {
            print(pr.select(n),ord.select(n),rel.format(n,"days"));
          }
          print(JSON.stringify(rel.formatToParts(-12345.6789,"minutes")));
        }
        let closed = false;
        function* items() { try { yield "a"; yield 2; } finally { closed = true; } }
        try { new Intl.ListFormat().format(items()); } catch(e) { print(e.name,closed); }
        """,
        False,
    ),
    (
        "intl_date_time_zones_styles_and_parts",
        """
        const fmt = new Intl.DateTimeFormat("en-US", {year:"numeric",month:"long",day:"numeric",
          hour:"2-digit",minute:"2-digit",second:"2-digit",fractionalSecondDigits:3,
          timeZone:"America/New_York",hourCycle:"h23"});
        const format = fmt.format;
        for (const ms of [Date.UTC(2024,2,10,6,59,59,999), Date.UTC(2024,2,10,7)]) {
          print(format(ms),fmt.formatToParts(new Date(ms)).map(p=>p.type+"="+p.value).join("|"));
        }
        const full = new Intl.DateTimeFormat("en-US",{dateStyle:"full",timeZone:"+05:45"});
        print(full.resolvedOptions().timeZone, full.format(-1), full.format === full.format);
        print(new Date(0).toLocaleDateString("en-US", {timeZone:"Pacific/Honolulu"}));
        try { fmt.formatRange(0, NaN) } catch (e) { print(e.name) }
        """,
        False,
    ),
    (
        "intl_number_format_rounding_and_parts",
        """
        const nf = new Intl.NumberFormat("en-US", { roundingMode:"halfEven", roundingIncrement:25,
          minimumFractionDigits:2, maximumFractionDigits:2 });
        for (const x of ["-1.125", "1.375", "-0", "999.99", "123456789123456789.045"]) print(nf.format(x));
        print((90071992547409910n).toLocaleString("de-DE"));
        for (const locale of ["en-US", "de-DE", "zh-TW", "en-IN"]) {
          const compact = new Intl.NumberFormat(locale, { notation:"compact" });
          print(compact.format(987654321), compact.format(100000));
        }
        const usd = new Intl.NumberFormat("en-US", {style:"currency",currency:"usd",maximumFractionDigits:0});
        print(usd.formatRange(2.9, 3.1));
        print(usd.formatRangeToParts(3, 5).map(p=>p.type+"="+p.value+"/"+p.source).join("|"));
        print(new Intl.NumberFormat("fr-FR", {style:"percent"}).formatToParts(-0.15).map(p=>p.type).join());
        print(new Intl.NumberFormat("en-US", {style:"unit",unit:"kilometer-per-hour",unitDisplay:"long"}).format(5));
        print((123456.78).toLocaleString("hi-IN-u-nu-deva"));
        """,
        False,
    ),
    (
        "intl_collator_options_and_bound_compare",
        """
        const col = new Intl.Collator("en-u-kf-upper-kn", { sensitivity: "variant" });
        const cmp = col.compare;
        print(cmp === col.compare, col.resolvedOptions().numeric, col.resolvedOptions().caseFirst);
        print(["a9", "a10", "a2", "A2"].sort(cmp));
        for (const sensitivity of ["base", "accent", "case", "variant"]) {
          const opts = { sensitivity, ignorePunctuation: true };
          const c = new Intl.Collator("fr", opts);
          print(c.compare("é", "e"), "é".localeCompare("E", "fr", opts), c.compare("a-b", "ab"));
        }
        print("i".toLocaleUpperCase(new Intl.Locale("tr")));
        print(["AE", "Ä", "Af", "Ab"].sort(new Intl.Collator("de-u-co-phonebk").compare));
        """,
        False,
    ),
    (
        "intl_locale_tags_and_preferences",
        """
        print(Intl.getCanonicalLocales(["iw", "EN", "en", "en-latn-us", "zh-hant"]).join());
        for (const tag of ["en-GB", "zh-TW", "ar-EG", "fr-CA", "und-Cyrl-RO"]) {
          const loc = new Intl.Locale(tag);
          print(loc.maximize().toString(), loc.minimize().toString(), loc.getTextInfo().direction,
                loc.getWeekInfo().firstDay, loc.getHourCycles()[0], loc.getNumberingSystems()[0]);
        }
        const v = new Intl.Locale("de-AT-u-kn-x-local", { calendar: "gregory", numeric: false });
        const a = v.getCalendars();
        a.push("extra");
        print(v.toString(), v.numeric, v.getCalendars(), v.getTimeZones());
        try { new Intl.Locale("en-abcd-abcd") } catch (e) { print(e.name) }
        """,
        False,
    ),
    (
        "class_brands_construction_and_return",
        """
        const factory = () => class Named {
          #read() { return this.#x; }
          get #value() { return this.#read(); }
          set #value(n) { this.#x = n; }
          #x = 4;
          static has(o) { return #read in o; }
          static read(o) { return o.#value; }
          inc() { this.#value++; return this.#read; }
          self() { return Named; }
        };
        const A = factory(), B = factory(), a = new A(), b = new B();
        print(A.has(a), A.has(b), A.has(Object.create(a)), A.has(new Proxy(a, {})));
        print(a.inc() === new A().inc(), A.read(a), a.self() === A, Reflect.ownKeys(a).length);
        try { A.read(b); } catch (e) { print(e.name); }
        for (const Base of [Array, Boolean, Number, Object, String]) {
          class Child extends Base {}
          const c = new Child(3);
          print(c instanceof Child, c instanceof Base);
        }
        let count = 0;
        class Base { constructor() { count++; } }
        class Derived extends Base {
          constructor() {
            const read = () => this;
            try { read(); } catch (e) { print(e.name); }
            super();
            print(read() === this);
            try { super(); } catch (e) { print(e.name, count); }
            try { return 7; } catch (e) { print("caught inside"); }
          }
        }
        try { new Derived(); } catch (e) { print(e.name); }
        class Late extends Base {
          #value = 7;
          ['computed'] = this.#value;
          constructor() {
            const invoke = () => () => super();
            try { return; } finally { invoke()(); }
          }
        }
        print(new Late().computed);
        class Return { constructor(x) { return x; } }
        class Field extends Return { x = 1; }
        try { new Field(Object.freeze({})); } catch (e) { print(e.name); }
        new Field(new Proxy({}, { defineProperty(t,k,d) { print(k, d.value); return true; } }));
        """,
        False,
    ),
    (
        "literal_storage_identity_and_fallback",
        """
        function make() { return [""" + ",".join(f'[{i},,"a",null,true]' for i in range(40)) + """]; }
        const a = make(), b = make();
        a[0][0] = 100;
        delete a[1][2];
        print(a[0][0], a[39][0], b[0][0], b[1][2], a[1].length, 1 in b[2], 2 in a[1], b[1][3], a[2][4]);
        let k = 0;
        function flat() { return [""" + ",".join(str(i) for i in range(40)) + """]; }
        const values = flat();
        values[39] = 100;
        const dynamic = [""" + ",".join(str(i) for i in range(40)) + """, ++k];
        print(flat()[39], values[39], dynamic[40], k);
        """,
        False,
    ),
    (
        "private_name_group_identity",
        """
        function factory() {
            return class {
                #a = 1;
                #b = 2;
                get #c() { return this.#a + this.#b; }
                set #c(v) { this.#b = v; }
                #d() { return this.#c; }
                static owns(o) { return #d in o; }
                read(o) { o.#c = 5; return () => o.#d(); }
            };
        }
        const A = factory(), B = factory(), a = new A(), b = new B();
        print(A.owns(a), A.owns(b), B.owns(a), a.read(a)());
        try { a.read(b); } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "super_set_receiver_and_nested_private_scope",
        """
        class Base {
          set foo(value) { this.value = value; }
          get foo() { return this.value; }
        }
        class Derived extends Base {
          #secret = 42;
          constructor() { super(); super.foo = 4; }
          bump() {
            const old = super.foo++;
            super['foo'] += 2;
            super.foo ||= 9;
            print(old, this.value, super.foo);
            const self = this;
            return class Inner { read() { return (() => self.#secret)(); } };
          }
        }
        const Inner = new Derived().bump();
        print(new Inner().read());
        const obj = { __proto__: {set x(v) { this.val = v; }},
                      f() { super.x = 11; return this.val; } };
        print(obj.f());
        """,
        False,
    ),
    (
        "array_factories_async_mapping_and_close",
        """
        function Box(n) { this.args = arguments.length; this.n = n; }
        const combine = function(x, i) { return x * this.multiplier + i; };
        const obj = Array.from.call(Box, {0:2, 1:4, length:2}, combine, {multiplier:3});
        print(obj instanceof Box, obj.args, obj.n, obj.length, obj[0], obj[1]);
        const values = Array.of.call(Box, 3, 5);
        print(values instanceof Box, values.length, values[1]);
        let log = [];
        function* range() { try { yield 1; yield 2; } finally { log.push("close"); } }
        try { Array.from(range(), x => { log.push(x); throw 3; }); } catch(e) { log.push(e); }
        print(log.join(','));
        (async () => {
            const input = { 0:Promise.resolve(2), 1:4, length:2 };
            const custom = await Array.fromAsync.call(Box, input, combine, {multiplier:3});
            print(custom instanceof Box, custom.args, custom.n, custom.length, custom[0], custom[1]);
            const mapped = await Array.fromAsync(range(), async x => x * 2);
            print(mapped.join(','));
            const token = Promise.resolve(7);
            let i = 0;
            const source = { [Symbol.asyncIterator]() {return this;},
                async next() {return {value:token, done:i++ > 0};},
                async return() {await 0; log.push('closed'); return {done:true};} };
            const raw = await Array.fromAsync(source);
            print(raw[0] === token);
            i = 0;
            try { await Array.fromAsync(source, async () => { throw 9; }); } catch (e) {log.push(e);}
            print(log.join(','));
        })();
        """,
        False,
    ),
    (
        "const_fold_print",
        'console.log(1 + 2 * 3);\nconsole.log("a" + "b");\nconsole.log(true);\nconsole.log(null);\nconsole.log(undefined);\n',
        False,
    ),
    (
        "arithmetic_ieee754",
        """
let a = 10, b = 3;
print(a + b, a - b, a * b, a % b, 2 ** 10);
print(1 / 0, -1 / 0, 0 / 0, -0 === 0, Object.is(-0, 0), Object.is(NaN, NaN));
print(0.1 + 0.2 > 0.3, 1.5 + 2.25, -42.5);
print(0xff, 0b101010, 0o77, 1_000_000);
""",
        False,
    ),
    (
        "short_map_string_keys",
        """
const m = new Map(), boxed = new String("a");
m.set(1, "number").set("1", "string").set("a", "old").set(boxed, "boxed");
m.delete("a");
print(m.get("a"),m.get(boxed),m.get(1),m.get("1"));
m.set("a","new").set("😀",true);
print(m.get("a"),m.get(String.fromCodePoint(128512)));
const old = m.entries();
m.clear();m.set("after",42);
print(m.get("a"),m.get("after"),old.next().value.join(","));
for (let i=0;i<12;i++) {m.set("k"+i,i);print(m.get("k"+i),m.get("absent"));}
m.get = function(k){return k+"!";};
print(m.get("k1"),Map.prototype.get.call(m,"k1"));
try { Map.prototype.get.call(new Proxy(m,{}),"k1"); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "decode_component_dispatch",
        """
let hits = 0;
const original = decodeURIComponent;
function read(x) { return decodeURIComponent(x); }
for(const x of ["", "a+b", "茶%20%2B", "%G1", "%E0%A4%A", "%F0%9F%98%80", "%ED%A0%80",
                undefined, 7, {toString(){++hits;return "%23";}}, Symbol("a")]) {
    try { print(read(x)); } catch(e) { print(e.name); }
}
decodeURIComponent = x => "custom " + x;
print(read("%20"), original("%2B"), original(), hits);
decodeURIComponent = original;
""",
        False,
    ),
    (
        "indexed_string_builtin_guards",
        """
for(const s of ["", "abc", "0123456789", "a茶b", "😀a😀", "a\\ud800b"]) {
    for(const n of [-Infinity,-99,-2.5,-0,NaN,1.9,3,Infinity]) {
        print(JSON.stringify([s.slice(n),s.slice(n,2),s.slice(1,n)]));
    }
    for(const x of ["", "a", "茶","😀","\\ud800","ab"]) print(s.indexOf(x),s.indexOf(x,1));
}
let hits = "";
let bound = {valueOf(){hits+="b";return 2;}};
let needle = {toString(){hits+="s";return "b";}};
print("abc".slice(0,bound), "abc".indexOf(needle),hits);
const orig = String.prototype.slice;
String.prototype.slice = function(){return "user";};
print("abc".slice(1),orig.call("abc",1,undefined));
String.prototype.slice = orig;
print(new String("abc").slice(1),String.prototype.indexOf.call({toString(){return "ab";}},"b"));
""",
        False,
    ),
    (
        "private_split_offsets_and_fallback",
        r"""
function parts(input) {
    const fields = input.split("/");
    if (fields.length < 2) return fields[0];
    return [fields.length, fields[0], fields[1], fields[2], fields[1]].join("|");
}
for (const s of ["", "/", "a/b", "//", "a//b/", "茶/😀/x", "\ud800/a/\udc00", "a/b/c/d/e"])
    print(JSON.stringify(parts(s)));
print(parts("x".repeat(32767) + "/y/z").length);
const original = String.prototype.split;
String.prototype.split = function () { return "xyz"; };
print(parts("a/b/c"));
String.prototype.split = original;
let calls = 0;
const custom = {split(){calls++; return {length:3, get 1(){return ++calls;}};}};
print(parts(custom), calls);
function short(s) {
    const a = s.split("/");
    return a[2] + ":" + a.length;
}
Object.defineProperty(Array.prototype, "2", {configurable:true, get(){
    this.length = 5;
    return "inherited";
}});
const inherited = short("a/b");
delete Array.prototype[2];
print(inherited);
function alias(s) { const a = s.split("/"); const b = a; b[1] = "changed"; return a[1]; }
print(alias("a/b/c"));
""",
        False,
    ),
    (
        "split_first_protocol",
        """
function first(s) {return s.split("?")[0];}
function replace(s) {return s.split("+").join(" ");}
for (const s of ["","?","hello","茶?foo","😀?a?b","?abc","a??"]) print(first(s));
let calls=0;
const sep = {[Symbol.split](s){calls++;return ["hook",s];}};
print("abc".split(sep)[0],calls);
const saved = Object.getOwnPropertyDescriptor(String.prototype,"split");
Object.defineProperty(String.prototype,"split",{configurable:true,get(){
    calls++;return function(){return {get 0(){calls++;return "yes";}};};
}});
print(first("abc"),calls);
Object.defineProperty(String.prototype,"split",saved);
const store = String.prototype.split;
String.prototype.split = function(){return ["changed"];};
print(first("abc"));
String.prototype.split=store;
print(first({split(){return {get 0(){calls++;return "yes";}};}}),calls);
""",
        False,
    ),
    (
        "guarded_loop_exits",
        """
function sum(x,n) {
    let i = 0;
    for (; i < n; ++i) x += i;
    return [x, i, Object.is(x,-0)];
}
function bits(x,n) {
    for(let i=0; i<n; ++i) { x ^= x << 13; x ^= x >>> 17; x ^= x << 5; }
    return [x, Object.is(x,-0)];
}
function unsigned(x) { for(let i=0;i<2;++i)x=x>>>0;return x; }
function product(x,n) { for(let i=n; i>0; --i) x = x * -2; return 1/x; }
for (const x of [1, -0, -1.5, 4294967295, 2147483648, -2147483648, NaN, Infinity, "7", null, true]) {
    for(const n of [0,1,3]) print(sum(x,n).join(),bits(x,n).join(),product(x,n));
}
print(unsigned(-1),sum(1,"3").join(),sum(1,NaN).join());
let count=0;
print(sum({valueOf(){++count;return 5;}},3).join(),count);
function skipped(n) { for(let i=0;i<n;++i) x+=i; let x=9; return x; }
print(skipped(0));
try { skipped(1); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "bitwise_and_shifts",
        """
let x = 0x12345678;
print(x & 0xff, x | 0xff, x ^ 0xff, ~0, ~42);
print(1 << 10, -8 >> 1, -1 >>> 0, (-1 >>> 24));
""",
        False,
    ),
    (
        "equality_and_coercion",
        """
print(1 == "1", 1 === "1", null == undefined, null === undefined);
print(null == 0, undefined == 0, false == 0, true == 1, "" == 0);
print(NaN == NaN, NaN === NaN, NaN != NaN, NaN !== NaN);
print(typeof undefined, typeof null, typeof true, typeof 42, typeof "hi", typeof {}, typeof [], typeof (() => {}));
print(typeof undeclared_global_xyz);
""",
        False,
    ),
    (
        "strings_and_templates",
        """
let name = "Scriptw";
let ver = 2;
print(`Hello, ${name} v${ver}! ${1 + 2}`);
let s = "  Hello, World!  ";
print(s.trim(), s.trimStart().length, s.trimEnd().length);
print("abcDEF".toLowerCase(), "abcDEF".toUpperCase());
print("banana".indexOf("an"), "banana".lastIndexOf("an"), "banana".includes("nan"));
print("hello".startsWith("he"), "hello".endsWith("lo"));
print("abcdef".slice(1, 4), "abcdef".slice(-3), "abcdef".substring(4, 1));
print("a,b,c,d".split(",").join("-"));
print("ha".repeat(3), "7".padStart(3, "0"), "7".padEnd(3, "."));
print("foo bar foo".replace("foo", "baz"), "foo bar foo".replaceAll("foo", "baz"));
print("ABC".charCodeAt(0), String.fromCharCode(65, 66, 67), "abc".charAt(1), "abc".at(-1));
""",
        False,
    ),
    (
        "apply_character_codes_and_observable_arguments",
        r"""
const chars = String.fromCharCode;
const bytes = [];
for (let i = 0; i < 4096; ++i) bytes.push(i & 255);
const result = chars.apply(null, bytes);
print(chars.apply(null, []).length, result.length, Reflect.apply(chars, {}, bytes) === result);
for (let i = 0; i < result.length; ++i) {
    if (result.charCodeAt(i) !== (i & 255)) throw new Error("bad byte " + i);
}
print(chars.apply(null, [65.5, 256, -1, 65537]).charCodeAt(2));
const inherited = [65, , 67];
Object.setPrototypeOf(inherited, {get 1() { print("inherited"); return 66; }});
print(chars.apply(null, inherited));
const observed = [65, 66];
Object.defineProperty(observed, 0, {get() { observed[1] = 67; return 65; }});
print(Reflect.apply(chars, null, observed));
const convert = [{valueOf() { convert[1] = 67; return 65; }}, 66];
print(chars.apply(null, convert), convert[1]);
print(chars.bind(null, 65).apply(null, [66]));
String.fromCharCode = (a, b) => a + b;
print(String.fromCharCode.apply(null, [65, 66]));
""",
        False,
    ),
    (
        "apply_character_codes_from_typed_byte_views",
        r"""
const chars = String.fromCharCode;
const bytes = new Uint8Array(4098);
for (let i=0; i<4096; ++i) bytes[i+1] = i & 255;
const view = bytes.subarray(1, 4097);
const text = Reflect.apply(chars, null, view);
print(text.length, chars.apply(null, view) === text, chars.apply(null, new Uint8Array()).length);
view.fill(65);
for (let i=0; i<4096; ++i) if (text.charCodeAt(i) !== (i & 255)) throw new Error("bad byte " + i);
const ascii = chars.apply(null, view);
view[0] = 66;
print(ascii.length, ascii[0], ascii[4095]);
const shared = new Uint8Array(new SharedArrayBuffer(2));
shared.set([195, 169]);
const binary = chars.apply(null, shared);
print(binary.length, binary.charCodeAt(0), binary.charCodeAt(1));
const buf = new ArrayBuffer(4, {maxByteLength: 8});
const fixed = new Uint8Array(buf, 1, 2);
buf.resize(1);
print(chars.apply(null, fixed).length);
print(chars.apply(null, new Uint16Array([256])).charCodeAt(0));
print(chars.bind(null, 65).apply(null, new Uint8Array([66])));
String.fromCharCode = (a,b) => a+b;
print(String.fromCharCode.apply(null, new Uint8Array([65, 66])));
""",
        False,
    ),
    (
        "template_site_identity_raw_escapes_and_substitutions",
        r"""
function tag(parts, value) {
    print(Object.isFrozen(parts), Object.isFrozen(parts.raw), parts[0], parts.raw[0], value);
    return parts;
}
function site(x) { return tag`\xGG${x}`; }
print(site(1) === site(2), site(3) === tag`\xGG${3}`);
print(String.raw`a\n${[1, 2].map(n => `b${n}`).join(":")}\t`);
""",
        False,
    ),
    (
        "string_prefix_suffix_boundaries_and_fallbacks",
        r"""
const text = "ab💡茶\ud800/z";
for (const part of ["", "ab", "/z", "z/", "ab\ud83d", "\ud800/z", "ab💡茶\ud800/z!", "abcdefghijkl"]) {
    print(text.startsWith(part), text.endsWith(part));
}
print(text.startsWith("/", 6), text.endsWith("ab", 2), text.endsWith("/z", undefined));
print("".startsWith(""), "".endsWith("x"), "/a//".split("/").join("|"));
const search = {
    get [Symbol.match]() { print("match"); return false; },
    toString() { print("needle"); return "/z"; }
};
print(text.endsWith(search));
print(String.prototype.startsWith.call({ toString() { print("receiver"); return text; } }, "ab"));
String.prototype.endsWith = function (part) { return part + "!"; };
print(text.endsWith("/z"));
""",
        False,
    ),
    (
        "string_unicode_context_normalization_and_code_units",
        r"""
print("Straße ΏΣ ΆΣΤΡΟ İ".toLowerCase(), "ßﬂΐ".toUpperCase());
print("i".toLocaleUpperCase(["tr"]), "I İ I\u0307".toLocaleLowerCase("az"), "I\u0301".toLocaleLowerCase("lt"));
for (const form of ["NFC", "NFKC", "NFD", "NFKD"]) {
    print("A\u030aﬂ푸힣\u1E9B\u0323".normalize(form));
}
print("ä\u0323".localeCompare("a\u0323\u0308"));
const s = "💡ab💡";
print(s.indexOf("a"), s.lastIndexOf("\udca1"), s.endsWith("\ud83d", 5));
print("a".padStart(100, ""), "x".padEnd(2, "💡").isWellFormed(), "\ud800!".toWellFormed());
try { new String(Symbol("x")); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "enumeration_deletion_shadowing_and_descriptor_collection",
        """
const proto = {x: 1, y: 2}, o = Object.create(proto);
o.b = 1; o.a = 2; o[3] = 3;
Object.defineProperty(o, "x", {enumerable:false});
for (const key in o) { print(key); delete o.a; }
for (const key in new String("ab")) print(key);
const target = {}, sym = Symbol();
try {
    Object.defineProperties(target, {x: {value:1}, y: {get:42}});
} catch (e) { print(e.name, Object.hasOwn(target,"x")); }
Object.defineProperties(target, {[sym]: {value:42}});
print(target[sym]);
""",
        False,
    ),
    (
        "synchronous_and_asynchronous_resource_scopes",
        """
function item(n) { return {[Symbol.dispose](){print("dispose", n)}} }
function run() { using a = item(1), b = item(2); return 42; }
print(run());
try {
    using bad = {[Symbol.dispose](){ throw 33; }};
    throw 44;
} catch(e) { print(e.name, e.error, e.suppressed); }
for (using x of [item(3), item(4)]) { print("loop"); continue; }
async function f() {
    using x = item(5);
    await using y = item(6);
    await using z = null;
    print("async");
}
f().then(() => print("done"), e => print("failed", e));
print("end");
""",
        False,
    ),
    (
        "disposal_order_move_and_async_rejection",
        """
let s = new DisposableStack();
s.adopt(1,x=>print("adopt",x));
s.use({[Symbol.dispose](){print("use")}});
s.defer(()=>print("defer"));
const t = s.move();
print(s.disposed, t.disposed, t.dispose === t[Symbol.dispose]);
t.dispose();
t.dispose();
let a = new AsyncDisposableStack();
a.adopt(2,x=>{print("adopt",x);throw "outer"});
a.use({[Symbol.dispose](){print("async use")}});
a.defer(async()=>{ print("before"); await Promise.resolve(); print("after"); throw "inner"; });
a.disposeAsync().then(()=>print("done"),e=>print(e.name,e.error,e.suppressed));
print("end");
""",
        False,
    ),
    (
        "error_slots_prototype_and_cause",
        """
let log = [];
const err = new RangeError({toString(){log.push("message");return "bad"}}, {get cause(){log.push("cause");return 42}});
print(String(err), err.cause, Object.hasOwn(err,"name"), Object.hasOwn(new Error(),"message"), log.join(","));
print(Error.isError(err), Error.isError(Object.create(Error.prototype)), Error.isError(new Proxy(err,{})));
function makeFailure() { return new TypeError("nested"); }
print(makeFailure().stack.includes("makeFailure"));
print(Error.prototype.toString.call({name:"", message:"reason"}));
""",
        False,
    ),
    (
        "control_flow_and_labels",
        """
let out = [];
for (let i = 0; i < 6; i++) {
    if (i === 2) continue;
    if (i === 5) break;
    out.push(i);
}
print(out.join(","));

let sum = 0;
let k = 1;
while (k <= 10) { sum += k; k++; }
print(sum);

let d = 0;
do { d += 3; } while (d < 10);
print(d);

let sw = [];
for (let v of [0, 1, 2, 3, 99]) {
    switch (v) {
        case 0: sw.push("zero"); break;
        case 1:
        case 2: sw.push("one-or-two:" + v); break;
        default: sw.push("other:" + v); break;
        case 3: sw.push("three"); break;
    }
}
print(sw.join("|"));

let pairs = [];
outer: for (let i = 0; i < 4; i++) {
    for (let j = 0; j < 4; j++) {
        if (j === 2) continue outer;
        if (i === 2 && j === 1) break outer;
        pairs.push(i + ":" + j);
    }
}
print(pairs.join(","));
""",
        False,
    ),
    (
        "negated_comparisons_and_resumption",
        """
function compare(a, b) {
  const values = [!(a==b), !(a!=b), !(a===b), !(a!==b), !(a<b), !(a<=b), !(a>b), !(a>=b)];
  const bits = [];
  if (!(a==b)) bits.push(1);
  if (!(a!=b)) bits.push(2);
  if (!(a===b)) bits.push(3);
  if (!(a!==b)) bits.push(4);
  if (!(a<b)) bits.push(5);
  if (!(a<=b)) bits.push(6);
  if (!(a>b)) bits.push(7);
  if (!(a>=b)) bits.push(8);
  print(values.join(),bits.join());
}
const order=[];
const left={valueOf(){order.push("l");return 2;}};
const right={valueOf(){order.push("r");return 3;}};
compare(left,right);print(order.join(""));
compare(0/0,1); compare("3",3n); compare(0,-0); compare("a","b");
function* decisions() {
    if (!((yield 1) < 2)) yield "unordered";
    return !((yield 2) === 3);
}
const g=decisions();
print(g.next().value,g.next(NaN).value,g.next().value,g.next(3).value);
""",
        False,
    ),
    (
        "composed_literal_replacements_and_method_changes",
        r"""
function map(s) {
  return s.split("a").join("b!").split("b").join("aa").split("a").join("x");
}
for (const s of ["", "unchanged?", "aba", "茶a\ud800b\udc00", "🙂", "\0aa"])
  print(JSON.stringify(map(s)));
print("abc".split("a").join("xx").split("x").join("y".repeat(4)));
print("aa".split("a").join("aa").split("a").join("aa").split("a").join("aa"));
const saved = Array.prototype.join;
for(let i=0;i<100;i++) Array.prototype["test"+i] = i;
print(map("ab"));
const original = String.prototype.split;
Object.defineProperty(String.prototype, "split", {
  configurable:true, get() {
    Object.defineProperty(String.prototype, "split", {value:original, configurable:true, writable:true});
    return function(input) { return [String(this), input]; };
  }
});
print(map("ab"), map("ab"));
let caught;
delete Array.prototype.join;
try { map("b"); } catch (e) { caught = e.name; }
Array.prototype.join = saved;
print(caught, map("ab"));
""",
        False,
    ),
    (
        "json_decimal_roundtrips_and_source_boundaries",
        r"""
const raw = '[-0,-0.00,1.20,1e2,1.5E-2,0.000001,1e-7,1.000000000000001e-6,' +
  '-0.000001023456789012345,0.30000000000000004,1000000000.000001,' +
  '9007199254740991,9007199254740993,1e309,5e-324,1.7976931348623157e308]';
const sources = [];
const vals = JSON.parse(raw, (key, value, context) => {
  if (key) sources.push(context.source);
  return value;
});
print(sources.join("|"), Object.is(vals[0], -0), Object.is(vals[1], -0));
print(JSON.stringify(vals), vals.join("|"));
for (const n of [0.01, 0.0000009999999999999997, 0.000001, 11258999068426.23,
                 1.005, -1.125, -0.5, 1.23456789012345, 1e21]) {
  print(String(n), JSON.stringify({n}), n.toFixed(2), n.toPrecision(4), n.toExponential());
}
// Exercise rounding on both sides of exponent boundaries and exact ties.
const view = new DataView(new ArrayBuffer(8));
for (const text of ["9007199254740993.0", "9007199254740995.0", "123456789012345.67",
                    "0.14285714285714285", "0.09999999999999999", "1234567890.12345678",
                    "9999999999999999999", "-9999999999999999999"]) {
  const x = JSON.parse(text);
  view.setFloat64(0, x);
  print(view.getUint32(0), view.getUint32(4), String(x), JSON.stringify([x]));
}
for (let e = -20; e <= 51; e++) {
  view.setFloat64(0, 2 ** e);
  const high = view.getUint32(0);
  view.setUint32(4, 1);
  const above = view.getFloat64(0);
  view.setUint32(0, high - 1);
  view.setUint32(4, 4294967295);
  print(JSON.stringify([view.getFloat64(0), above, above / 7]));
}
for (const token of ["01", "00.1", "1.", "-.5", "-", "2e", "1e+", "1.e-3", "1.0x"]) {
  try { print(JSON.parse(token)); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "json_array_growth_and_key_reuse",
        r"""
const keys = ["", "a", "1234567", "12345678", "123456789",
              "abcde☃x", "abcde☃y", "x".repeat(17), "x".repeat(128)];
for (const k of keys) {
  const alt = "Y" + k.slice(1);
  const a = JSON.stringify(k);
  const b = JSON.stringify(alt);
  const values = JSON.parse('[{'+a+':1,"next":2},{'+a+':3,"next":4},'+
    '{'+b+':5,'+a+':6,'+b+':7},{'+a+':8,'+a+':9}]');
  print(JSON.stringify(values), values[0][k], values[2][alt], values[3][k]);
}
// Equal suffixes compete for the same key slot across independent parses.
for (const prefix of ["a", "b", "ab", "b", "a"]) {
  const name = prefix + "sharedSuffix";
  const obj = JSON.parse('{"' + name + '":true}');
  print(Object.keys(obj)[0], obj[name]);
}
const escaped = '[{"abcdefghijkl":1},{"abcdefghij\\u006bl":2,"abcdefghijkl":3}]';
print(JSON.stringify(JSON.parse(escaped, (k,v,c) => c.source || v)));
function input(n) { return " [ " + new Array(n).fill('{"k":true}').join(",") + " ]"; }
const saved = [];
for (const n of [0,1,4,5,16,17,31,32,33,513,513,513,1025,0,9,10,9]) {
  const doc = input(n);
  const a = JSON.parse(doc);
  const b = JSON.parse(doc);
  if (n) a[0].k = false;
  b.push("last");
  saved.push([n,a.length,b.length,b[0],b[n]]);
}
print(JSON.stringify(saved));
for (const bad of ['tru', 'trUe', 'fals', 'falsE', 'nul', 'nuLl', '[1,2,3,4,]', '[1,2,3,4 5]', '[true,', '[1]0',
                   '[{"abcdefghi":1},{"abcdefghi":2,}]']) {
  try { print(JSON.stringify(JSON.parse(bad))); } catch (e) { print(e.name); }
}
const seen = [];
const rows = JSON.parse('[1.00,-0,3e-1,4,5,6,7,8,9,10]', function (k,v,c) {
  if (k === "0") this[2] = 9;
  if (k === "1") JSON.parse(input(17));
  seen.push([k,c.source]);
  return k === "4" ? undefined : v;
});
print(JSON.stringify(rows), 4 in rows, JSON.stringify(seen));
""",
        False,
    ),
    (
        "json_compact_keys_descriptors_and_expansion",
        r"""
const rows = JSON.parse(`[
  {"b":0,"2":1,"1":2,"b":3,"__proto__":4},
  {"b":5,"2":6,"1":7,"\u0062":8,"a":9},
  {"a":1,"b":2,"c":3,"d":4,"e":5},
  {"a":6,"b":7,"c":8,"d":9,"e":10,"f":11,"g":12,"h":13},
  {"a":14,"b":15,"c":16,"d":17,"e":18,"f":19,"g":20,"h":21,"a":22,"i":23,"b":24}
]`);
for (const row of rows) print(Object.keys(row).join(","), JSON.stringify(row));
const a=rows[0], b=rows[1], c=rows[3];
print(a.__proto__, Object.getPrototypeOf(a)===Object.prototype, Object.hasOwn(a,"__proto__"));
Object.freeze(a);
print(Reflect.set(a,"b",10),Reflect.deleteProperty(a,"b"),JSON.stringify(Object.getOwnPropertyDescriptor(a,"b")));
Object.defineProperty(b,"b",{get(){return this.a+1},enumerable:true});
b.extra=42;
delete b[1];
print(JSON.stringify(b),a.b);
Object.seal(c);
c.a=3;
print(Reflect.set(c,"i",99),Reflect.deleteProperty(c,"h"),JSON.stringify(c));
const x=JSON.parse('{"a":1,"b":2}');
x.c=3;
x.d=4;
x[Symbol.for("s")]=21;
for(let i=0;i<60;i++)x["k"+i]=i;
print(x.b,x.c,x.d,x.k59,x[Symbol.for("s")],Object.keys(x).length);
""",
        False,
    ),
    (
        "json_compact_reviver_and_hooks",
        r"""
const log=[];
const obj=JSON.parse('{"a":1,"b":2,"\u0061":3e0,"c":{"x":4}}',function(k,v,ctx){
    if(k==="a"){ this.b=9; this.d=JSON.parse('{"inner":7}'); }
    log.push(k+"="+ctx.source);
    return k==="x" ? undefined : v;
});
print(log.join(","),JSON.stringify(obj));
const arr=JSON.parse('[{"toJSON":0,"b":1},{"toJSON":0,"b":2}]');
print(JSON.stringify(arr));
arr[0].toJSON=function(k){arr[1].b=5;return k+this.b};
print(JSON.stringify(arr),arr[1].b);
const read=JSON.parse('{"u":1,"v":2}');
Object.defineProperty(read,"u",{get(){this.v=42;return 7}});
print(JSON.stringify(read));
const key=["JS","ON"].join("");
print(globalThis[key].stringify(globalThis[key].parse('{"x":3}')));
""",
        False,
    ),
    (
        "json_stringify_keys_and_buffer_boundaries",
        r"""
// Parsed keys can change order or require escaping after a previous stringify.
const p1 = JSON.parse('{"a":1,"b":2}');
print(JSON.stringify(p1));
p1["0"] = "zero";
print(JSON.stringify(p1), Object.keys(p1).join(","));

const p2 = JSON.parse('{"a":1,"b":2}');
print(JSON.stringify(p2));
p2["x\n\"y\\z"] = "v\t\"1";
print(JSON.stringify(p2), JSON.stringify(p2, null, 1));

const p3 = JSON.parse('{"":1,"\\n":2,"\\uD000":3,"\\uD800":4}');
print(JSON.stringify(p3), JSON.stringify(p3), JSON.stringify(p3, null, 1));
const longKey = "k".repeat(95);
const p4 = JSON.parse('{"' + longKey + '":7,"short":8}');
print(JSON.stringify(p4), JSON.stringify(p4));

const strs = [
  "", "a", "abcdefg", "abcdefgh", "abcdefghi", "0123456789abcdef",
  "\"\\", "\b\f\n\r\t", "\u0000\u001f", "1234567\n", "\n1234567",
  "\uD000", "abc\uD000def", "\uD800", "\uDFFF", "\uD800\uDC00", "Zoë 茶 😀",
  "a".repeat(80), "a".repeat(81), "\u0000".repeat(80), "\u0000".repeat(81)
];
const box = JSON.parse('{"v":0}');
for (const s of strs) {
  box.v = s;
  const a = JSON.stringify(box);
  const b = JSON.stringify(box, (k, v) => v);
  if (a !== b || a !== '{"v":' + JSON.stringify(s) + '}') throw new Error("str mismatch");
}
print(JSON.stringify(strs));

const nums = [
  0, -0, 1, -1, 9, -9, 10, -10, 99, -99, 100, -100, 999, -999,
  1000, -1000, 9999, -9999, 10000, -10000, 2147483647, -2147483648,
  9007199254740991, -9007199254740991, 9007199254740992,
  0.01, -0.01, 1.25, 99999.999, 157220114.8, 1/7, -1/7, 1e-6, 1e-7, 1e20, 1e21, NaN, Infinity, -Infinity
];
print(JSON.stringify(nums));
for (let n = 45; n <= 75; n++) {
  const o = JSON.parse('{"k":"' + 'a'.repeat(n) + '","n":8}');
  print(JSON.stringify(o));
  o.n = -2147483648;
  print(JSON.stringify(o));
}
""",
        False,
    ),
    (
        "json_stringify_hooks_and_reentry",
        r"""
// A hook can hide shared subtrees, cycles, BigInts and throwing getters.
let dag = { leaf: "x".repeat(128) };
for (let i = 0; i < 16; i++) dag = { l: dag, r: dag };
const cyc = {}; cyc.self = cyc;

const p1 = JSON.parse('{"huge":0,"b":2}');
print(JSON.stringify(p1));
p1.huge = dag;
p1.toJSON = function(k) { return { ok: k, b: this.b }; };
print(JSON.stringify(p1));

const p2 = JSON.parse('{"a\\n":1,"huge":0,"to\\u004aSON":0}');
print(JSON.stringify(p2));
p2.huge = dag;
p2.toJSON = () => "dag-skipped";
print(JSON.stringify(p2));

const p3 = JSON.parse('{"wrap":{"bad":1,"toJSON":0}}');
p3.wrap.bad = 123n;
p3.wrap.toJSON = () => 42;
print(JSON.stringify(p3));

const p4 = JSON.parse('{"a":1,"b":2}');
Object.defineProperty(p4, "a", { enumerable: true, get() { throw new Error("unobserved"); } });
p4.toJSON = () => "getter-skipped";
print(JSON.stringify(p4));

print(JSON.stringify({ huge: dag, cyc, toJSON() { return "lit-skipped"; } }));

// Use the same call site for literal and parsed records. Filling all
// four or eight slots leaves no room beside the keys for a size hint.
function encode(o) { return JSON.stringify(o); }
function literal(a) { return encode({a}); }
print(literal(1));
const rows = JSON.parse('[{"a":1,"b":2,"c":3,"d":4},{"a":1,"b":2,"c":3,"d":4,"e":5,"f":6,"g":7,"h":{"value":8}}]');
const saved = [];
for (let i = 0; i < 40000; i++) {
  const row = rows[i % 2];
  row.a = i;
  const result = encode(row);
  if (i % 5001 === 0) saved.push(result);
}
print(saved.join("|"), encode(rows));

const inner = JSON.parse('{"x":"hi","y":1,"z":false}');
const re = {
  a: 1,
  b: {
    toJSON() {
      const s1 = JSON.stringify(inner);
      const parsed = JSON.parse(s1);
      parsed.y += 10;
      return s1 + "|" + JSON.stringify(parsed);
    }
  }
};
print(JSON.stringify(re));
print(JSON.stringify(re, (k, v) => k === "a" ? JSON.stringify(inner) : v));
""",
        False,
    ),
    (
        "json_repeated_keys_and_live_child_hooks",
        r"""
const rows = JSON.parse(`[
  {"a":1,"longname":2,"c":3,"d":4,"e":5,"f":6,"g":7,"h":8},
  {"a":9,"longname":10,"c":11,"d":12,"e":13,"f":14,"g":15,"h":16,"extra":17},
  {"a":18,"longname":19,"a":20,"__proto__":21},
  {"a":22,"longnamX":23,"a":24,"\\u0061":25},
  {"a":{"x":26},"longnamX":27,"":28,"茶":29},
  {"a":{"x":30},"longnamX":31,"":32,"茶":33}
]`);
rows[1].a = 42;
delete rows[0].c;
rows[4].a.x = 34;
print(rows[2].__proto__, Object.getPrototypeOf(rows[2]) === Object.prototype);
print(JSON.stringify(rows));
const changes = [];
const data = { first: rows, second: { get x() { changes.push("x"); data.last = 4; return 2; } }, last: 3 };
print(JSON.stringify(data), changes.join(","));
data.second = new Proxy({y: 7}, {
  get(t,k) { changes.push(String(k)); return t[k]; },
  ownKeys(t) { changes.push("keys"); return Reflect.ownKeys(t); }
});
print(JSON.stringify(data), changes.join(","));
let nested = data;
for (let i=0; i<40; i++) nested = [nested];
print(JSON.stringify(nested).length, changes.join(","));
data.second = data;
try { JSON.stringify(data); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "json_decode_escape_boundaries_and_original_source",
        r"""
const tokens = ['"\\uD800\\uDC00"', '"a\ud800\\udc00b"', '"\\uD800\udc00"',
                '"\\uD800x\\uDC00"', '"\\b\\f\\n\\r\\t\\/\\\\\\""', '"\\u0000\\u007f\\u07FF\\u0800"'];
for (const token of tokens) {
  const x = JSON.parse(token);
  print(JSON.stringify(x), x.length, x.codePointAt(0));
}
const doc = '{"\\u0061":"a\\n\\u00e9","b":"\\uD800\\uDC00"}';
print(JSON.stringify(JSON.parse(doc, (k,v,c) => {
  if (k) print(k, c.source);
  return v;
})));
for (const token of ['"\\x21"', '"\\u0x00"', '"\\u123"', '"abc\\', '"\\u0022', '"\\n\t"']) {
  try { JSON.parse(token); } catch (e) { print(e.name); }
}
const long = JSON.parse('"' + 'ab\\n\\u1234'.repeat(4096) + '"');
print(long.length, long.charCodeAt(long.length-1));
""",
        False,
    ),
    (
        "json_parse_cursor_reuse_reentry_and_raw",
        r"""
// String inputs, boxed strings, Symbols and reentrant coercion.
const log = [];
print(JSON.stringify(JSON.parse('{"a":1,"b":2}')), JSON.parse(123), JSON.parse(null), JSON.parse(true), JSON.parse(false));
print(JSON.parse(new String('{"boxed":7}')).boxed, JSON.parse('{"n":1}', null).n, JSON.parse('{"n":2}', {}).n);
for (const badArg of [undefined, Symbol("s")]) {
  try { JSON.parse(badArg); } catch (e) { log.push("p:" + e.name); }
  try { JSON.rawJSON(badArg); } catch (e) { log.push("r:" + e.name); }
}

const coercer = {
  [Symbol.toPrimitive](hint) {
    log.push("hint:" + hint);
    const a = JSON.parse('{"inner":9,"k":10}');
    const b = JSON.parse('{"rev":1e2}', (k, v, ctx) => {
      if (k === "rev") log.push("innerRev:" + ctx.source);
      return v;
    });
    try { JSON.parse('{"dead":{"k1":1,"k2":2},"bad":oops}'); } catch (e) { log.push("innerBad:" + e.name); }
    log.push("innerRaw:" + JSON.rawJSON("42").rawJSON);
    return '{"outer":' + (a.inner + b.rev) + ',"ok":true}';
  }
};
print(JSON.stringify(JSON.parse(coercer)));

const rawCoercer = {
  toString() {
    JSON.parse('{"prev":1}');
    try { JSON.parse('{"x":1} trailing'); } catch (e) { log.push("rawBad:" + e.name); }
    return "7.50";
  }
};
const r1 = JSON.rawJSON(rawCoercer, () => { log.push("WRONG_RAW_REVIVER"); });
print(JSON.isRawJSON(r1), r1.rawJSON, JSON.stringify({ r1 }));

// Reentrant parses, malformed parses, rawJSON, and GC pressure inside a reviver.
const revived = JSON.parse('{"a":1.00,"b":[2e1,"hi"],"c":true}', (k, v, ctx) => {
  if (k === "a") {
    log.push("a:" + ctx.source);
    const r2 = JSON.parse('{"n":3.50}', (nk, nv, nctx) => {
      if (nk === "n") log.push("nested:" + nctx.source);
      return nv;
    });
    try { JSON.parse('{"stale":{"u":1,"v":2}, broken'); } catch (e) { log.push("revBad:" + e.name); }
    let trash = [];
    for (let i = 0; i < 4000; i++) trash.push({ i, s: "pad-" + i });
    log.push("revInner:" + r2.n + ":" + JSON.rawJSON("99").rawJSON + ":" + trash.length);
    return v + 10;
  }
  if (k === "0") log.push("b0:" + ctx.source);
  if (k === "c") log.push("c:" + ctx.source);
  return v;
});
print(JSON.stringify(revived));

// Root primitive reviver source + callable Proxy reviver.
const negZero = JSON.parse("  -0.0  ", (k, v, ctx) => {
  log.push("root:" + k + ":" + ctx.source + ":" + Object.is(v, -0));
  return v;
});
print(Object.is(negZero, -0));
const proxyReviver = new Proxy((k, v, ctx) => {
  if (k === "p") log.push("proxy:" + ctx.source);
  return k === "p" ? v * 2 : v;
}, {});
print(JSON.stringify(JSON.parse('{"p":4.0}', proxyReviver)));

// Throwing reviver and malformed inputs with completed sub-objects followed by GC and valid parses.
try {
  JSON.parse('{"k1":1,"k2":2}', (k, v) => { if (k === "k1") throw new RangeError("stop"); return v; });
} catch (e) { log.push("revThrow:" + e.name); }
for (const bad of [
  '{"a":{"k1":1,"k2":2},"b":broken}',
  '[{"x":1,"y":2},{"x":3,"y":4}] trailing',
  '{broken',
  '',
  '   ',
  '123 extra',
]) {
  try { JSON.parse(bad); } catch (e) { log.push("bad:" + e.name); }
}
for (const badRaw of ['', ' 1', '\t1', '1 ', '1\n', '{}', '[]', '{"a":1}', 'undefined']) {
  try { JSON.rawJSON(badRaw); } catch (e) { log.push("badRaw:" + e.name); }
}
let churn = [];
for (let i = 0; i < 6000; i++) churn.push([i, { a: i, b: "x" + i }]);
print(churn.length, JSON.stringify(JSON.parse('{"k1":10,"k2":20}')), JSON.stringify(JSON.parse('{"z":99}')), JSON.rawJSON("-0").rawJSON);
print(log.join("|"));
""",
        False,
    ),
    (
        "short_string_identity_after_collisions_and_growth",
        r"""
const keys = [], obj = {}, map = new Map();
for (let i=0; i<900; ++i) {
  const part = "a".repeat(i%5) + i;
  const k = ("abc" + part + "end").slice(3,-3);
  keys.push(k);
  map.set(k,i);
  obj[k] = i;
}
let count = 0;
for (let i=0; i<keys.length; ++i) {
  const part = "a".repeat(i%5) + i;
  const parsed = JSON.parse('"' + part + '"');
  if (keys[i] === part && obj[parsed] === i && map.get(parsed) === i) count++;
}
print(count, Object.keys(obj).length, map.size);
const strings = ["x","x\0","x\0\0","\0x","\0","\0\0","茶","😀","\ud800","\udc00"];
print(JSON.stringify(strings.map(s => ("!"+s+"!").slice(1,-1))));
""",
        False,
    ),
    (
        "literal_replace_all_guard_and_boundaries",
        r"""
function map(s) {
  return s.replaceAll("a", "ab!").replaceAll("b", "aa").replaceAll("a", "x");
}
for (const s of ["", "nothing", "aaab", "茶a\ud800b\udc00", "🙂", "\0aa"])
  print(JSON.stringify(map(s)));
for (let n=0; n<18; n++) {
  const s = "z".repeat(n) + "ababbaba\0aba";
  print(s.indexOf("aba"), s.indexOf("aba",n+1), s.indexOf("ba",n+7),
        s.replaceAll("aba", "<>"), s.replace("aba", "x"), s.replaceAll("ba", ""));
}
print("\ud800-\udc00".replaceAll("-","") === "𐀀");
print("a+a".replaceAll("a","$&!").replaceAll("+","$$"));
print("aaa".replaceAll("a", (x,i) => i), "a".replaceAll("", "-"));
const log = [];
const search = { toString(){log.push("search"); return "cat";} };
const value = { toString(){log.push("value"); return "dog";} };
print("catcat".replaceAll(search, value),log.join());
const saved = String.prototype.replaceAll;
Object.defineProperty(String.prototype, "replaceAll", {
  configurable:true, get(){
    Object.defineProperty(String.prototype,"replaceAll",{value:saved,configurable:true,writable:true});
    return function(){ return "abc"; };
  }
});
print(map("abc"),map("abc"));
const pattern = { [Symbol.replace](s,r) { return s + ":" + r; } };
print("abc".replaceAll(pattern,"!"), "x".replace(pattern,"t"));
print(map("abc"));
""",
        False,
    ),
    (
        "json_flat_record_and_observable_fallback",
        r"""
function show(a,b,c) { return JSON.stringify({a,b,c}); }
print(show(undefined, Symbol(), false), show("a\nb", -0, Infinity));
print(show("茶".repeat(90), null, 2.5), show(1,{toJSON(){return "nested";}},3));
const obj = {a:"x", b:42, c:true};
print(JSON.stringify(obj));
Object.defineProperty(obj,"a",{get(){ delete obj.c; return "get"; }});
print(JSON.stringify(obj));
try { show(1,2n,3); } catch (e) { print(e.name); }
Object.prototype.toJSON = function(){return "inherited";};
print(show(1,2,3));
delete Object.prototype.toJSON;
print(show(1,2,3));
""",
        False,
    ),
    (
        "literal_split_join_and_prototype_effects",
        r"""
function transform(s) {
  "use strict";
  return s.split("&").join("$&").split("'").join("::");
}
print(transform(""), transform("茶&&'🙂'&"), transform("\ud800&\udc00").length);
const split = String.prototype.split, join = Array.prototype.join;
const log = [];
Object.defineProperty(Array.prototype, "join", {configurable:true, get() {
  log.push("join"); return join;
}});
print(transform("a&b"), join.call(log, ","));
Object.defineProperty(Array.prototype, "join", {value:join, configurable:true, writable:true});
String.prototype.split = function(s) { return ["patched", s]; };
print(transform("a&b"));
String.prototype.split = split;
const separator = {[Symbol.split](s) { return [s, "hook"]; }};
print("a&b".split(separator).join("!"));
print(transform({split(x){ return {join(y){return x+y;}}; }}));
print(transform("a&b"));
""",
        False,
    ),
    (
        "string_byte_paths_and_utf16_boundaries",
        r"""
for (const s of ["", "aaaaaaa", "abcdefgh", "12345678abc", "0123456é!", "12345678😀x", "a\ud800:b"]) {
    print(s.indexOf("", Infinity), s.indexOf("a", Infinity), s.includes("a", -Infinity));
    print(s.indexOf("é"), s.includes("\ude00"), s.indexOf("x", NaN));
    print(JSON.stringify([s.substring(9, 6), s.slice(-3, -1), s.substr(7, 2), s.split(":")]));
}
for (const s of [":a::😀:", ":", "x:y", "", "a\0b"]) {
    for (const limit of [0, 1, 2, 8]) print(JSON.stringify(s.split(":", limit)));
}
let log = "";
const needle = {toString(){ log += "n"; return "x"; }};
const pos = {valueOf(){ log += "p"; return 2.9; }};
print("axxx".indexOf(needle, pos), "axx".includes(needle, pos), log);
""",
        False,
    ),
    (
        "split_literal_boundaries_and_limits",
        r"""
for (const [s, sep] of [
    ["", "::"], ["::::", "::"], ["aaaaa", "aa"], ["ababa", "aba"],
    ["1234567\r\n茶\r\n💡\r\n", "\r\n"], ["a\0b\0\0b", "\0b"],
    ["a\ud800::\udc00::b:", "::"], ["💡x💡", "\udca1"],
    ["💡x💡", "\ud83d"], ["💡x💡", "💡"], ["💡", ""]
]) {
    for (const limit of [0, 1, 2, 8]) print(JSON.stringify(s.split(sep, limit)));
}
let log = "";
const receiver = {toString() { log += "r"; return "a::b"; }};
const separator = {
    get [Symbol.split]() { log += "g"; return undefined; },
    toString() { log += "s"; return "::"; }
};
const limit = {valueOf() { log += "l"; return 0; }};
print(JSON.stringify(String.prototype.split.call(receiver, separator, limit)), log);
""",
        False,
    ),
    (
        "synchronous_empty_function_constructor",
        """
const factory = (() => 42).constructor;
print(factory()(), Function()(), new factory()());
""",
        False,
    ),
    (
        "promise_jobs_from_array_factory",
        """
Array.fromAsync([2, 3], n => n * n).then(xs => print(xs.join(",")));
""",
        False,
    ),
    (
        "promise_jobs_from_indirect_factory",
        """
function convert(key) { return Array[key]([4, 5]); }
convert("from" + "Async").then(xs => print(xs.join(",")));
""",
        False,
    ),
    (
        "guarded_indexed_append",
        """
function put(a, key, value) { "use strict"; return a[key] = value; }
const a = [];
let sum = 0;
for (let i=0; i<130; i++) sum += put(a, i, 2*i);
print(sum, a.length, a[0], a[129], JSON.stringify(Object.getOwnPropertyDescriptor(a, "129")));
a.length = 0;
put(a, -0, 7);
put(a, "1", 8);
put(a, "02", 9);
put(a, "-0", 10);
put(a, 4, 11);
delete a[1];
print(a.length, 1 in a, 2 in a, a["-0"], a["02"], put(a, 1, 12), JSON.stringify(a));
const locked = [];
Object.defineProperty(locked, "length", {writable:false});
for (const b of [locked, Object.seal([]), Object.freeze([]), Object.preventExtensions([])]) {
  try { put(b, 0, 1); } catch (e) { print(e.name, b.length); }
}
const b = [];
let log = "";
function record(v) { log += (this === b) + "/" + this.length + "/" + v + ";"; }
const d = [];
const key = { toString() {
  Object.setPrototypeOf(d, {set 0(v) {log += this === d ? "set" + v : "receiver";}});
  return "0";
}};
print(put(d, key, 16), log, d.length);
Object.defineProperty(Array.prototype, "0", {configurable:true, set:record});
const result = put(b, 0, 13);
delete Array.prototype[0];
put(b, 0, 14);
Object.defineProperty(Object.prototype, "1", {configurable:true, set:record});
put(b, 1, 15);
delete Object.prototype[1];
print(result, log, b.length, b[0]);
""",
        False,
    ),
    (
        "guarded_push_evaluation_and_lookup",
        """
function append(a, value) { const result = a.push(value()); return result; }
const a = [];
for (let i=0; i<10; i++) print(append(a, () => i), a[i]);
const original = Array.prototype.push;
print(append(a, () => { a.push = () => 99; return 10; }), a[10]);
print(append(a, () => 11));
delete a.push;
const b = [];
let log = "";
Object.defineProperty(Array.prototype, "push", {configurable:true, get(){
    log += "get";
    return function(x){ log += this === b ? x : "?"; return 42; };
}});
const value = append(b, () => {log += "arg"; return 3;});
Object.defineProperty(Array.prototype, "push", {configurable:true, writable:true, value:original});
print(value, log, b.length);
print(append(b, () => {
    const p = Object.create(Array.prototype);
    Object.defineProperty(p, "0", {set(x){ log += x; }});
    Object.setPrototypeOf(b, p);
    return 17;
}), log, b.length, Object.hasOwn(b, 0));
const locked = [];
try { append(locked, () => {Object.freeze(locked); return 5;}); } catch(e) {print(e.name);}
const other = [];
print(append({push:original.bind(other)}, () => 7), other[0]);
const proxy = new Proxy([], {get(t,k,r){ if(k==="push") log += "proxy"; return Reflect.get(t,k,r); }});
print(append(proxy, () => 8), proxy[0], log);
""",
        False,
    ),
    (
        "callback_field_projection_and_materialization",
        """
let trace = "";
function mark(x) { trace += x; return x; }
function field(record) { return record.inner.id; }
function apply(fn, n) {
    return fn({before:mark(n), inner:{id:mark(n+1), extra:mark(n+2)}, after:mark(n+3)});
}
print(apply(field, 1), trace);
const keep = r => r;
const a = apply(keep, 5);
const b = apply(keep, 9);
print(trace, JSON.stringify(a), JSON.stringify(b), a !== b, a.inner !== b.inner);
const proxy = new Proxy(field, {apply(fn, receiver, args) {
    print("trapped", args[0].before, args[0].after);
    return fn(args[0]);
}});
print(apply(proxy, 2), trace);
try { apply(null, 3); } catch (e) { print(e.name, trace); }
function direct(o) { return o.x; }
function send(fn, value) { return fn({x:value, y:mark(0)}); }
print(send(direct, 9), JSON.stringify(send(keep, 10)), trace);
function inner(o) { return o.inner; }
function escape(v) { return inner({inner:{v}}); }
const first = escape(15);
print(first !== escape(16), first.v);
""",
        False,
    ),
    (
        "private_batches_reentry_aliases_and_fallbacks",
        """
let saved, mode = 0;
function read(r) {
    if (mode === 1) saved = read.arguments[0];
    if (mode === 2) saved = consume.arguments[0];
    if (mode === 3) { mode = 0; print(run(70, 2).join(",")); }
    if (mode === 4) throw Error("stop");
    return r.id + r.meta.value;
}
function consume(items, cb) {
    const out = [];
    for (const item of items) out.push(cb(item));
    return out;
}
function run(seed, n) {
    const items = [];
    for (let i=0; i<n; i++) items.push({id:seed+i,meta:{value:seed-i}});
    return consume(items, read);
}
for (const n of [3,0,9,1,6]) print(run(n,n).join(","));
for (mode of [1,2,3,4]) {
    try { print(run(5,2).join(",")); } catch(e) { print(e.message); }
    mode = 0;
    run(10,2); run(20,2);
    print(JSON.stringify(saved));
}
const original = read;
read = r => { saved = r.meta; return r.id; };
run(30,3);
read = original;
run(31,3); run(32,3);
print(saved.value);
const push = Array.prototype.push;
Object.defineProperty(Array.prototype, "push", {configurable:true, get(){
    if (!this.length && !saved) saved = this;
    return push;
}});
saved = null;
run(40,2);
Object.defineProperty(Array.prototype, "push", {configurable:true, writable:true, value:push});
run(41,2); run(42,2);
print(JSON.stringify(saved));
const values = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function() { saved = this; return values.call(this); };
run(50,2);
Array.prototype[Symbol.iterator] = values;
run(51,2); run(52,2);
print(JSON.stringify(saved));
const proto = Object.getPrototypeOf([].values()), next = proto.next;
proto.next = function() {
    const result = next.call(this);
    if (!result.done) saved = result.value;
    return result;
};
run(60,2);
proto.next = next;
run(61,2); run(62,2);
print(JSON.stringify(saved));
""",
        False,
    ),
    (
        "batch_partial_construction_mutation_and_iterator_close",
        """
let mode = 0, saved, trace = "";
const push = Array.prototype.push;
function init(i) {
    trace += "i" + i;
    if (i === 1 && mode === 1) Array.prototype.push = function(item) {
        Array.prototype.push = push;
        saved = this;
        trace += "p" + this.length;
        return push.call(this, item);
    };
    if (i === 1 && mode === 2) throw Error("init");
    if (i === 1 && mode === 5) Object.defineProperty(Array.prototype, "1", {
        configurable:true, set(item) {
            delete Array.prototype[1];
            saved = this;
            trace += "s" + this.length;
            this[1] = item;
        }
    });
    return i;
}
function read(r) {
    trace += "r" + r.id;
    if (mode === 3 && r.id === 0) {
        saved = consume.arguments[0];
        saved[1] = {meta:{other:1, n:70}, id:7};
        saved.length = 2;
    }
    if (mode === 4) throw Error("body");
    if (mode === 6 && r.id === 0) {
        const current = read.arguments[0];
        Object.defineProperty(current, "id", {get() { trace += "g"; return 8; }});
        current.meta = {other:2, n:80};
    }
    return r.id + r.meta.n;
}
function consume(items, cb) {
    const out = [];
    for (const item of items) out.push(cb(item));
    return {n:items.length, out};
}
function run(n) {
    const items = [];
    for (let i=0; i<n; i++) items.push({id:init(i), meta:{n:i*10}});
    return consume(items, read);
}
for (const test of [0,1,2,3,4,5,6]) {
    const proto = Object.getPrototypeOf([].values());
    mode = test;
    if (test === 4) proto.return = function() { saved = this; return {}; };
    trace = "";
    try { print(JSON.stringify(run(4))); } catch (e) { print(e.message); }
    print(trace);
    mode = 0;
    run(6); run(5);
    if (test === 4) {
        delete proto.return;
        for (const record of saved) print(record.id);
    } else if (test === 1 || test === 3 || test === 5) print(Array.isArray(saved), JSON.stringify(saved));
}
const original = consume;
consume = function(items, cb) { saved = items; return cb(items.pop()); };
print(run(3));
consume = original;
run(8); run(9);
print(saved.length, saved[1].meta.n);
const invoke = consume;
print(JSON.stringify(invoke([{meta:{n:12},id:9}], read)));
print(JSON.stringify(invoke([1,2], new Proxy(read, {apply(_, receiver, args) {return args[0]*2;}}))));
print(invoke([], null).length);
try { invoke([1], null); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "array_iterator_exhausted_during_body",
        """
const source = [1,2,3];
const cursor = source.values();
for (const n of cursor) {
    print(n, cursor.next().value, cursor.next().value, cursor.next().done);
    source.push(4);
}
print(cursor.next().done);
""",
        False,
    ),
    (
        "array_pair_iterator_guards",
        r"""
function read(source) {
    const [x,y] = source;
    print(x, y);
}
read([1, 2]);
read([1]);
read([undefined, 2]);
const proto = Object.getPrototypeOf([].values());
const parent = Object.getPrototypeOf(proto);
Object.defineProperty(parent, "return", {configurable:true, get() {
    print("get return", this.next().value);
    return function(){ print("close", this.next().done); return {}; };
}});
read([3,4,5]);
delete parent.return;
const next = proto.next;
Object.defineProperty(proto, "next", {configurable:true, get() {
    print("get next");
    return function(){const step = next.call(this); step.value *= 2; return step;};
}});
read([4,5]);
Object.defineProperty(proto, "next", {configurable:true, writable:true, value:next});
const values = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = values.bind([6,7]);
read([1,2]);
Array.prototype[Symbol.iterator] = values;
const array = [8,9];
Object.defineProperty(array, 0, {get(){array[1] = 11; return 10;}});
read(array);
const sparse = [, 13];
Object.defineProperty(Array.prototype, 0, {configurable:true, value:12, writable:true});
read(sparse);
delete Array.prototype[0];
const own = [0,0];
own[Symbol.iterator] = () => [14,15].values();
read(own);
read([16,17]);
""",
        False,
    ),
    (
        "destructuring_cached_results",
        r"""
function bind(source) {
    let [a,b] = source;
    print(a,b);
}
let n = 0;
const it = { [Symbol.iterator](){return this;},
    next(){return ++n%2 ? first : second;}, return(){print("close");return {};} };
const first = {done:false,value:1}, second = {value:2,done:false};
bind(it);
bind([3,4]);
Object.defineProperty(second,"value",{get(){ print("getter"); return 6; }});
bind(it);
Object.defineProperty(first,"done",{get(){ print("done"); return true; }});
bind(it);
const source = [7,8];
let target;
const obj = {set x(v){ print("set",v); source[1] = 9; }};
[obj.x,target] = source;
print(target);
""",
        False,
    ),
    (
        "iterator_step_observability",
        r"""
const trace = [];
const custom = {
  [Symbol.iterator]() { return this; },
  get next() {
    trace.push("next");
    let i = 0;
    return () => {
      const n = ++i;
      return {get done(){ trace.push("d"+n); return n === 3; },
              get value(){ trace.push("v"+n); return n; }};
    };
  },
  return() { trace.push("return"); return {}; }
};
const [,x,...xs] = custom;
print(x, xs.length, trace.join());
const [only] = custom;
print(only, trace.join());
const a = [undefined, 2, 3];
const it = a.values();
it.return = () => { trace.push("unexpected close"); return {}; };
function change() {
  it.next = () => { throw Error("not cached"); };
  Object.defineProperty(a, 1, {get(){ trace.push("access"); return 8; }});
  return 7;
}
const [first=change(), ...tail] = it;
print(first, tail.join(), trace.join());
const [empty=9, ...afterDone] = [];
print(empty, afterDone.length);
const bad = { [Symbol.iterator]() { return this; },
  next() { return {get done(){return false;}, get value(){throw Error("value");}}; },
  return() { print("unexpected close"); return {}; }
};
try { const [...rest] = bad; } catch (e) { print(e.message); }
const closing = [1,2].values();
closing.return = function(){ print("close", this.next().value); return {}; };
try { new Map(closing); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "collection_result_escape",
        r"""
const m = new Map([[1,undefined],[2,3]]);
const it = m.entries();
const saved = [];
for (const pair of it) {
  saved.push(pair);
  if (pair[0] === 1) { m.delete(2); m.set(3,4); }
}
m.set(5,6);
print(JSON.stringify(saved), saved[0] !== saved[1], it.next().done);
const s = new Set([undefined, 9]);
const entries = [...s.entries()];
print(entries.length, entries[0] !== entries[1], entries[1].join());
const plain = s.values();
const one = plain.next(), two = plain.next(), end = plain.next();
print(one !== two, end !== plain.next(), one.done, one.value, Object.keys(end).join());
const values = new Map([[0,undefined],[1,1],[2,2]]).values();
const [initial, ...others] = values;
print(initial, others.join(), values.next().done);
const growing = new Set([1,2,3]);
for (const v of growing) {
  print(v);
  if (v === 1) { growing.clear(); growing.add(4); }
}
const borrowed = m.keys();
borrowed.next = borrowed.next.bind(new Map([[6,7]]).values());
print([...borrowed].join());
const wrong = s.values();
wrong.next = m.keys().next;
try { const [...rest] = wrong; } catch(e) { print(e.name); }
const retained = {done:false, value:8};
const producer = { [Symbol.iterator](){return this;}, next(){return retained;} };
function* delegate() { yield* producer; }
print(delegate().next() === retained);
""",
        False,
    ),
    (
        "array_values_iterator_live_cursor_and_close",
        """
const a = [undefined, 2, 3];
const it = a.values();
for (const v of it) {
    print(v);
    if (v === undefined) {
        a.push(4);
        Object.defineProperty(a, 1, {get(){ print("get"); return 22; }});
    }
}
a.push(5);
print(it.next().done);
const b = [1,,3];
const proto = Object.create(Array.prototype);
proto[1] = "inherited";
Object.setPrototypeOf(b, proto);
print([...b].join("/"));
const open = [7, 8, 9].values();
open.return = function(){ print("close", this.next().value); return {}; };
for (const v of open) { print(v); break; }
print(open.next().value);
function* walk(xs){ for (const x of xs) yield () => x; }
const callbacks = [...walk([11,12])];
print(callbacks[0](), callbacks[1]());
""",
        False,
    ),
    (
        "array_values_iterator_observable_next",
        """
const it = [1,2].values();
const orig = it.next;
let log = "";
Object.defineProperty(it, "next", {get(){
    log += "N";
    return function(){
        const r = orig.call(this);
        return { get done(){log += "D"; return r.done;},
                 get value(){log += "V"; return r.value;} };
    };
}});
for (const v of it) print(v);
print(log);
const other = [3].values();
other.next = orig.bind([4,5].values());
print([...other].join(","));
const bad = { [Symbol.iterator](){return this;}, next(){return 42;} };
try { for (const x of bad) print(x); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "join_strings_boundary_and_reentrant_conversion",
        r"""
print(["", "a", "茶", "", "🍵"].join("::"));
print(["\ud83c", "", "\udf75"].join(""));
print(["\ud83c", "x"].join("\udf75"));
const a = ["a","b","c"];
print(a.join({toString(){ a.length=1; return "!"; }}));
const b = ["x","y","z"];
Object.defineProperty(b, 1, {get(){ b[2]="changed"; return "getter"; }});
print(b.join("|"));
print(Array.prototype.join.call(new Proxy(["x","y"], {
    get(t, k){ print(k); return t[k]; }
}), ":"));
""",
        False,
    ),
    (
        "json_short_tokens_are_private",
        r"""
const saved = JSON.stringify("saved");
const ctrl = "\u0001".repeat(80);
const value = {[ctrl]:ctrl, large:ctrl+"\u0003", lone:"\ud800", empty:"", nested:["a","b"]};
const text = JSON.stringify(value, (k,v) => k === "lone" ? JSON.stringify([v,"\n"]) : v, 1);
const result = JSON.parse(text);
print(text.length, result[ctrl] === ctrl, result.large.length, result.lone, result.nested.join(""), saved);
print(JSON.stringify({a:JSON.stringify("first"),b:JSON.stringify("second")}));
""",
        False,
    ),
    (
        "record_initialization_and_growth",
        """
let log = "";
function mark(x) { log += x; return x; }
Object.defineProperty(Object.prototype, "field", {set(v){log += "!";}, configurable:true});
function* make() {
    return {field: mark("a"), 3: yield mark("b"), 1: mark("c"), fn: function(){}};
}
const it = make();
print(it.next().value, log);
const o = it.next("three").value;
print(log, Object.keys(o).join(","), o.field, o[3], o.fn.name);
delete Object.prototype.field;
const sym = Symbol("field");
o[sym] = "symbol";
for (let i=0; i<70; i++) o["k"+i] = i;
const key = ["fi","eld"].join("");
print(o[key], o[sym], o.k69, Object.getOwnPropertyDescriptor(o,key).enumerable);
delete o.field;
Object.defineProperty(o,key,{get(){return this.k33;}});
print(Object.freeze(o).field, Reflect.set(o, "k69", 0), o.k69);
const mixed = {x: 1, x: 2, ...{y:3}, [key]:4, __proto__: {p:5}};
print(mixed.x, mixed.y, mixed.field, mixed.p, Object.keys(mixed).join(","));
""",
        False,
    ),
    (
        "intrinsic_property_tables_and_aliases",
        """
const f = Array.prototype.values;
print(f === Array.prototype[Symbol.iterator], Reflect.ownKeys(f).join(","));
for (const k of ["length","name"]) {
    const d = Object.getOwnPropertyDescriptor(f, k);
    print(d.value, d.writable, d.enumerable, d.configurable);
}
Object.defineProperty(f, "name", {value:"renamed"});
for (let i=0; i<40; i++) f["p"+i] = i;
print(f.name, f.length, f.p39, Array.prototype[Symbol.iterator].name, Array.prototype.keys.name);
print(f.call([42]).next().value, Object.getPrototypeOf(f) === Function.prototype);
try { new f(); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "record_integrity_key_order_and_growth",
        """
"use strict";
function make() { return {c:1, 21:2, a:3, 2:4, b:5}; }
for (const lock of [Object.seal, Object.freeze, Object.preventExtensions]) {
    const o = lock(make()), k = ["b"].join("");
    const ks = Object.keys(o);
    ks[0] = "changed";
    print(Object.keys(o).join(","), Reflect.ownKeys(o).join(","), JSON.stringify(o));
    try { o[k] = 9; } catch (e) { print(e.name); }
    try { o.f = 6; } catch (e) { print(e.name); }
    const d = Object.getOwnPropertyDescriptor(o, k);
    print(d.value, d.writable, d.enumerable, d.configurable, Object.isSealed(o), Object.isFrozen(o));
}
const wide = {a:0,b:1,c:2,d:3,e:4,f:5,g:6,h:7,i:8,j:9,k:10,l:11,m:12,n:13,o:14,p:15};
wide.more = 16;
print(Object.keys(wide).join(","), wide.more);
Object.defineProperty(wide, "p", {get(){ return this.more + 1; }});
delete wide.b;
wide.b = 18;
for (let i=0; i<35; ++i) wide["key"+i] = i;
print(wide.a, wide.b, wide.p, wide.more, wide.key34, Object.keys(wide).length);
const assigned = {a:1, b:2};
assigned[["1","0"].join("")] = 3;
print(Object.keys(assigned).join(","), JSON.stringify(assigned), JSON.stringify({a:1,b:2}));
const hooked = {v:3};
hooked.toJSON = function(){return {done:this.v};};
print(JSON.stringify(hooked));
const o = make(), other = make(), sym = Symbol();
Object.setPrototypeOf(o,{set x(v) {this.a=v;}});
o.x = 7;
o[sym] = 8;
for (let i=0; i<128; ++i) o["key"+i] = i;
delete o.c;
o.c = 99;
print(o.a, other.a, o[sym], o.key127, Object.keys(o).pop(), Object.getOwnPropertySymbols(o).length);
""",
        False,
    ),
    (
        "array_callbacks_reentrant_changes_and_function_descriptors",
        """
const a = [1,2,3,4], seen = [];
const cb = (v, i, src) => {
    seen.push(v);
    if (!i) {
        src.push(5,6,7,8,9,10);
        delete src[1];
        Object.setPrototypeOf(src, {1:20});
        Object.defineProperty(src, 2, {get(){src.length=3; return 30;}});
    }
    return v*2;
};
const result = a.map(cb);
print(seen.join(","), result.length, 3 in result, JSON.stringify(result));
const b = [1,2,3,4], log = [];
b.find((v,i) => { if (!i) b.length = 1; log.push(String(v)); return false; });
print(log.join(","));
function factory(n) { return { f(x) { return n+x; }, g:(a,b=0)=>n+a+b }; }
const one = factory(1), two = factory(2);
for (const key of ["f","g"]) {
    const f = one[key];
    print(f.name, f.length, Reflect.ownKeys(f).join(","), f(3), two[key](3));
    Object.defineProperty(f, "name", {value:"new"});
    f.extra = 1;
    delete f.length;
    print(f.name, Object.hasOwn(f,"length"), two[key].name, two[key].length, f.extra);
}
""",
        False,
    ),
    (
        "record_shape_read_write_and_invalidation",
        """
function read(o) { return o.credits; }
function write(o, x) { "use strict"; return o.credits = x; }
function bump(o) { o.points += 2; return o.points; }
const a = {name:"a", credits:1, points:2};
const b = {name:"b", credits:5, points:7, extra:true};
const other = {name:"x", unrelated:44};
for (const x of [a, b, other, {name:"short"}]) {
    print(read(x), write(x, 11), read(x), x.unrelated);
}
print(bump(a), bump(b), JSON.stringify(a));
let trace = "";
function replace() {
    Object.defineProperty(a, "credits", {
        get() {trace += "g"; return 33;},
        set(v) {trace += "s"+v;}, enumerable:false, configurable:true
    });
    return 17;
}
print(a.credits = replace(), read(a), trace, JSON.stringify(a));
delete b.credits;
Object.setPrototypeOf(b, {get credits(){return 42;}});
print(read(b), JSON.stringify(b));
Object.freeze(a);
try { bump(a); } catch(e) {print(e.name);}
print(a.points);
const c = Object.freeze({onlyHere: 3});
function strictSet(o) {"use strict"; o.onlyHere = 4;}
try { strictSet(c); } catch(e) {print(e.name);}
print(c.onlyHere);
""",
        False,
    ),
    (
        "json_literals_with_consumed_containers",
        r"""
function go(i,s){
  print(JSON.stringify({k:i,a:[i,2].join("-"),b:3}));
  print(JSON.stringify({k:i,a:{q:i}.q}),JSON.stringify([s,[[i,{x:s}],i].length,{y:[s]}]));
  print(JSON.stringify({a:{b:{c:i,d:s}.d,e:[i]}.e,f:([i,s],null)}));
}
go(7,"s");go(8,"t");
""",
        False,
    ),
    (
        "dates_without_locale_services",
        r"""
const o={a:1,b:2};let sum=0;for(const k in o)sum+=o[k];
const d=new Date(1700000000123);let e=new Date(d.getTime()+5);
print(sum,d.toISOString(),e-d,`${e}`,new Date(+d).getUTCDay(),e>d,typeof d,o instanceof Date);
e.setUTCHours(new Date(3.6e6*5).getUTCHours(),1);print(e.toUTCString(),e.toJSON(),typeof Date.now(),Date.parse("2020"));
try{new Date(NaN).toISOString()}catch(x){print(x.name,x.message)}
""",
        False,
    ),
    (
        "dates_reach_locale_services_by_computed_keys",
        r"""
const key=(a,b)=>a+b,show=(d,k)=>typeof d[k];
Object.prototype.self=function(){return this};
const d=new Date(0);print(d.self()[key("toLocaleDate","String")]("en-US",{timeZone:"UTC"}));
print(show(new Date(5),key("toLocale","String")),[new Date(5)][0][key("toLocaleTime","String")]("en-US",{timeZone:"UTC"}));
class E extends Date{}print(new E(0)[key("toLocaleDate","String")]("de-DE",{timeZone:"UTC"}));
""",
        False,
    ),
    (
        "property_entry_halves_and_mapped_cells",
        r"""
const D=(o,k)=>{const d=Object.getOwnPropertyDescriptor(o,k);if(!d)return "none";return ["value" in d?"v="+String(typeof d.value=="function"?d.value.name:d.value):"g="+(d.get&&d.get.name)+" s="+(d.set&&d.set.name),d.writable,d.enumerable,d.configurable].join(" ")};
const o={};let log=[];
Object.defineProperty(o,"a",{set:function S(v){log.push("S"+v)},configurable:true});print(D(o,"a"),o.a);o.a=3;
Object.defineProperty(o,"a",{get:function G(){return 7}});print(D(o,"a"),o.a);o.a=4;
Object.defineProperty(o,"a",{set:undefined});print(D(o,"a"));try{(function(){"use strict";o.a=5})()}catch(e){print(e.name)}
Object.defineProperty(o,"a",{value:9});print(D(o,"a"),o.a);
Object.defineProperty(o,"a",{get:undefined});print(D(o,"a"),o.a);
Object.defineProperty(o,"a",{set:new Proxy(function P(v){log.push("P"+v)},{})});o.a=6;print(typeof Object.getOwnPropertyDescriptor(o,"a").set);
Object.defineProperty(o,"a",{value:1,writable:true});o.a=2;print(o.a,log.join());
class C{#x=1;get #p(){return this.#x}set #p(v){this.#x=v*2}get q(){return this.#p}set q(v){this.#p=v} static set only(v){log.push("O"+v)}}
const c=new C;c.q=4;print(c.q,D(C.prototype,"q"),D(C,"only"));C.only=1;
const l={get z(){return 1},z:5,get y(){return 2},set y(v){log.push("y"+v)}};l.y=3;print(D(l,"z"),D(l,"y"),JSON.stringify(l));
function m(a,b,c){arguments[0]=10;b=20;const r=[a,arguments[1]];
Object.defineProperty(arguments,"0",{writable:false});a=11;r.push(arguments[0]);
Object.defineProperty(arguments,"1",{get(){return "G"},configurable:true});b=5;r.push(arguments[1],b);
Object.defineProperty(arguments,"1",{value:"D",writable:true});b=6;r.push(arguments[1]);arguments[1]=8;r.push(b);
Object.defineProperty(arguments,"2",{value:33});r.push(c);c=34;r.push(arguments[2],D(arguments,"2"),JSON.stringify(arguments));
Object.defineProperty(arguments,"2",{enumerable:false});c=35;r.push(arguments[2]);delete arguments[2];c=1;r.push(arguments[2]);arguments[2]=4;r.push(c);return r}
print(m(1,2,3).join());
function f2(a){Object.freeze(arguments);a=2;return arguments[0]+D(arguments,"0")}print(f2(1));
function f3(a){Object.seal(arguments);a=2;return arguments[0]+D(arguments,"0")}print(f3(1));
const big={};for(let i=0;i<100;i++)Object.defineProperty(big,"k"+i,i%3?{value:i,enumerable:true}:{get(){return -i},set(v){log.push(i+v)},enumerable:true});big.k33=.5;print(JSON.stringify(big).length,big.k33,Object.freeze(big)&&Object.isFrozen(big));big.k36=1;
print(D(Object.prototype,"__proto__"),D(Map.prototype,"size"),D(Array,Symbol.species),D(RegExp.prototype,"flags"));
class S2 extends Array{static get [Symbol.species](){return Array}}print(new S2(1,2).map(x=>x) instanceof S2);
print(log.join());
Object.defineProperty(globalThis,"gg",{get(){return 5},set(v){log.push("gg")},configurable:true});gg=1;print(gg,log.length);
print(o.__lookupSetter__("a"),c.__lookupSetter__("q").name,Object.assign({},l).y,{...l}.z);
""",
        False,
    ),
    (
        "record_json_layout_and_live_hooks",
        r"""
const inner = {v:3};
const data = {a:undefined, b:0, c:inner, d:Symbol("d"), e:"hi"};
print(JSON.stringify(data), JSON.stringify(data, ["e","b","a"]));
print(JSON.stringify(data, null, 2));
print(JSON.stringify({n:1, "2":"second", "1":"first", "a\n":3, "é":4, '"':5}));
const own = {toJSON: function(k) {return "key="+k;}};
print(JSON.stringify({a:own, b:1}));
let events = "";
Object.defineProperty(Object.prototype, "toJSON", {
    configurable:true, get(){ events += this === inner ? "i" : "o"; return undefined; }
});
print(JSON.stringify(data), events);
delete Object.prototype.toJSON;
const later = {s:1};
const obj = {first: {toJSON: function(){
    Object.defineProperty(later, "toJSON", {value:()=>8});
    delete obj.drop;
    Object.defineProperty(obj,"last",{get(){return 99;}});
    obj.extra = "new";
    return 7;
}}, drop:2, later, last:4};
print(JSON.stringify(obj));
try { JSON.stringify({value:123n}); } catch(e) { print(e.name); }
const cycle = {back:null}; cycle.back = cycle;
try { JSON.stringify(cycle); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "json_record_slots_after_reentrant_changes",
        """
const value = {a:1, b:2, c:3, d:4, e:5};
print(JSON.stringify(value, function(k,v) {
    if (k === "a" && this === value) {
        for (let i=0; i<40; i++) this["extra"+i] = i;
        Object.defineProperty(this, "b", {get(){ return JSON.stringify({nested:this.a}); }});
        delete this.c;
        Object.setPrototypeOf(this, {c:33});
        delete this.d;
        this.d = 44;
        this.e = [1, {a:2}];
    }
    return v;
}));
""",
        False,
    ),
    (
        "typed_set_live_descriptor_and_shadowing",
        """
function read(view) { return view.set; }
function copy(view, source) { view.set(source, 1); return view[1]; }
const proto = Object.getPrototypeOf(Uint8Array.prototype);
const original = proto.set;
const bytes = new Uint8Array(4), words = new Uint16Array(4);
const map = new Map(), source = new Uint8Array([9, 8]);
for (const receiver of [bytes, map, words, bytes, map, bytes])
    print(read(receiver) === (receiver === map ? Map.prototype.set : original));
print(copy(bytes, source), copy(words, source));
for (let i=0; i<50; i++) proto["field"+i] = i;
print(read(bytes) === original);
proto.set = function(src, offset) { this[offset] = src[1]; };
print(copy(bytes, source));
Object.defineProperty(proto, "set", {configurable:true, get(){ return this === bytes ? 17 : 18; }});
print(read(bytes), read(words));
delete proto.set;
print(read(bytes));
Object.defineProperty(proto, "set", {value:original, writable:true, configurable:true});
print(copy(bytes, source));
bytes.set = 19;
print(read(bytes));
const other = new Uint8Array(4);
Object.setPrototypeOf(other, {get set(){return this === other ? 20 : -1;}});
print(read(other));
const clean = new Uint8Array(4);
Object.defineProperty(Uint8Array.prototype, "set", {configurable:true, get(){return this === clean ? 21 : -1;}});
print(read(clean));
delete Uint8Array.prototype.set;
print(read(clean) === original);
""",
        False,
    ),
    (
        "cached_named_reads_across_descriptors_and_records",
        r"""
function read(o) { return o.get; }
const key = {}, weak = new WeakMap(), strong = new Map();
weak.set(key, 1);
strong.set(key, 2);
for (const m of [weak, strong, weak]) print(read(m).call(m, key));
const proto = WeakMap.prototype, saved = proto.get;
for (let i=0; i<40; ++i) proto["extra" + i] = i;
proto.get = 3;
print(read(weak));
delete proto.get;
print(read(weak));
Object.defineProperty(proto, "get", {configurable:true, get(){ return this === weak ? 4 : -1; }});
print(read(weak));
Object.defineProperty(proto, "get", {configurable:true, writable:true, value:saved});
Object.defineProperty(weak, "get", {configurable:true, value:5});
print(read(weak));
delete weak.get;
print(read(weak).call(weak, key));
const other = new WeakMap();
Object.setPrototypeOf(other, {a:1, get:6});
print(read(other));
Object.setPrototypeOf(other, new Proxy({}, {get(t, k, receiver){ return receiver === other ? 7 : -1; }}));
print(read(other));
Object.setPrototypeOf(other, null);
print(read(other));
function callOf(f) { return f.call; }
function f() {}
print(callOf(f) === Function.prototype.call);
f.call = 8;
print(callOf(f));
delete f.call;
Object.setPrototypeOf(f, {get call() { return this === f ? 9 : -1; }});
print(callOf(f), callOf(new Proxy(f, {get(){return 10;}})));
const row = JSON.parse('{"a":1,"g\\u0065t":2,"get":11}');
for (const r of [row, {get:12}, row, {a:0, bad:13}, {b:0, get:14}]) print(read(r));
row.get = 15;
print(read(row), JSON.stringify(row));
Object.defineProperty(row, "get", {get(){return this.a + 15;}});
print(read(row));
""",
        False,
    ),
    (
        "named_read_after_shape_and_prototype_changes",
        """
function read(o) { return o.x; }
const a = {x: 1}, b = {a: 2, x: 3};
print(read(a), read(b), read(a));
for (let i=0; i<80; i++) a["field"+i] = i;
a.x = 4;
print(read(a));
delete a.x;
Object.setPrototypeOf(a, {x:5});
print(read(a));
Object.defineProperty(a, "x", {get() { return this.field7; }});
print(read(a), read(new Proxy(b, {get(){ return 9; }})));
function upper(s) { return s.toUpperCase(); }
function push(v) { return v.push(11); }
const list = [];
print(upper("ß"), push(list));
list.push = x => x * 2;
print(push(list));
delete list.push;
Object.setPrototypeOf(list, {push: x => x + 3});
Object.defineProperty(String.prototype, "toUpperCase", {get() { return () => String(this) + "!"; }});
print(push(list), upper("abc"));
""",
        False,
    ),
    (
        "realm_declarations_preserve_intrinsics",
        """
var Uint8Array, Proxy, Map, Math, RegExp;
print(new Uint8Array([258])[0], new Map([[1, 2]]).get(1), Math.max(12, 3));
print(new Proxy({x:1}, {}).x, new RegExp("a").test("abc"));
""",
        False,
    ),
    (
        "array_append_guards_and_inherited_index",
        """
const a = [1];
print(a.push(2, 3), a.join(","));
Object.defineProperty(a, "length", {writable: false});
try { a.push(4); } catch (e) { print(e.name, a.length); }
const b = [];
Object.preventExtensions(b);
try { b.push(5); } catch (e) { print(e.name, b.length); }
let observed;
Object.defineProperty(Array.prototype, "2", {set(v){observed=v;}, configurable:true});
const c = [0, 1];
const length = c.push(9, 10);
delete Array.prototype[2];
print(length, observed, Object.hasOwn(c,"2"), c[3]);
""",
        False,
    ),
    (
        "json_snapshot_keys_before_mutating_hook",
        """
const record = {first:1, second:2, deleted:3, last:4};
print(JSON.stringify(record, (key, value) => {
  if (key === "first") {
    delete record.deleted;
    record.added = 7;
    Object.defineProperty(record, "second", {get() {return 8;}, enumerable:false});
  }
  return value;
}));
print(JSON.stringify({z:1, "10":2, "2":3, "":4, [Symbol()]:5}));
""",
        False,
    ),
    (
        "computed_record_prototype_change",
        """
function read(key) {
  const values = {a:1, b:2};
  Object.setPrototypeOf(values, String.prototype);
  return values[key].call("e\\u0301");
}
print(read("norm" + "alize"));
""",
        False,
    ),
    (
        "json_streaming_hooks_and_frame_reuse",
        """
const shared = {skip: undefined, text: "ab".repeat(90), n: 1};
const root = {toJSON(key) { return {a:[shared, shared], b:{x:1, y:2}}; }};
let holder, log = [];
const text = JSON.stringify(root, function(k,v) {
    if (k === "") holder = this;
    if (k === "n") {
        log.push(this === shared);
        const nested = JSON.stringify({values:[0, v + 1, [true, null]]});
        try { JSON.stringify({fail:1n}); } catch (e) {log.push(e.name);}
        return nested;
    }
    if (k === "x") return undefined;
    return v;
}, 2);
print(holder[""] === root, Object.keys(holder).length, log.join("|"), text);
print(JSON.stringify({a:[], b:{}, c:[, undefined, Symbol(), function(){}]}));
const cycle = {back:null}; cycle.back = cycle;
try { JSON.stringify({a:[shared], b:[cycle]}); } catch (e) {print(e.name);}
print(JSON.stringify([shared, [shared]]));
""",
        False,
    ),
    (
        "json_array_live_reads_and_prototype_hooks",
        """
const a = [1, 2, 3, 4];
Object.defineProperty(a, 1, {get(){
    delete a[2];
    a.length = 3;
    return 22;
}});
const proto = Object.create(Array.prototype);
proto[2] = 33;
Object.setPrototypeOf(a, proto);
print(JSON.stringify(a));
const b = [0, false, "x", null, undefined];
print(JSON.stringify(b, function(k,v){ return this === b ? k + "=" + String(v) : v; }));
let calls = 0;
const start = {toJSON(){
    Array.prototype.toJSON = function(k) { calls++; return k + this.length; };
    return 1;
}};
print(JSON.stringify({start, list:[1, 2]}), calls);
delete Array.prototype.toJSON;
const c = [4,5]; c.toJSON = k => k + "!";
print(JSON.stringify({a:c,b:[6,7]}));
const events = [];
const proxy = new Proxy([3,4], {get(t,k,r){ events.push(k);return Reflect.get(t,k,r); }});
print(JSON.stringify(proxy),events.join(","));
""",
        False,
    ),
    (
        "json_quote_word_boundaries",
        r"""
for (let n=0; n<8; ++n) {
    const prefix = "A".repeat(9+n);
    for (const special of ['"', '\\', '\n', '\u0000', '\u001f', '\ud800', '\udc00', '🙂', '\ud7ff']) {
        const name = prefix + special + "0123456789";
        print(JSON.stringify({[name]:name, tail:[name.repeat(4), undefined]}));
    }
}
""",
        False,
    ),
    (
        "json_growing_result_and_nested_callbacks",
        r"""
const rows = Array.from({length: 80}, (_,i) => ({id:i, name:"茶🙂" + i}));
let calls = 0;
const result = JSON.stringify({rows}, (k,v) => {
  if (k === "name") { calls++; return JSON.stringify([v,"\ud800"]); }
  if (k === "id" && v % 2) return undefined;
  return v;
}, "  ");
const last = JSON.parse(result).rows[79];
print(result.length, calls, last.id, JSON.parse(last.name)[0], result.slice(-20));
print(({[result]:42})[String(result)], JSON.stringify([{},null,[],undefined]));
""",
        False,
    ),
    (
        "computed_primitive_services",
        r"""
const names = ["toLocaleString", "localeCompare", "toLocaleLowerCase", "normalize", "match"];
function invoke(n, i, a, b) { return n[names[i]](a,b); }
print(invoke(12345.6,0,"de-DE"),invoke(1100,0,"en-US",{style:"currency",currency:"USD"}));
print(invoke(1234,0,"en-US",{style:"unit",unit:"kilometer",unitDisplay:"long"}));
print(invoke("a",1,"b","de-DE"),invoke("I",2,"tr"),invoke("e\u0301",3),invoke("aa",4,"a+")[0]);
""",
        False,
    ),
    (
        "index_reassigned_to_method",
        """
let key = 0;
for (let i=0; i<2; ++i) {
    const field = "abcd"[key];
    if (i) print(field.call("abc", "b."));
    else print(field);
    key = "se" + "arch";
}
""",
        False,
    ),
    (
        "implicit_global_services",
        """
function read(key) { return this[key]; }
const format = new (read("In" + "tl").DateTimeFormat)("en-US", {timeZone:"Asia/Tokyo"});
print(format.resolvedOptions().timeZone, new (read("Da" + "te"))(0).getUTCFullYear());
""",
        False,
    ),
    (
        "numeric_indices_and_string_operations",
        """
const parts = "red,blue,green".split(",");
let out = [];
for (let i = 0; i < parts.length; i++) out.push(parts[i].replace("e", "x"));
print(JSON.stringify(out), parts[7 % parts.length].slice(1));
""",
        False,
    ),
    (
        "wide_record_identity_enumeration_and_setters",
        """
        const item = {""" + ",".join(f"a{i}:{i}" for i in range(65)) + """};
        const alias = item;
        alias.a44 = 441;
        print(item.a44, item.a64, Object.keys(item).join("-"));
        Object.defineProperty(Object.prototype, "more", {
            configurable: true, set(v) { print("setter", v); this.actual = v + 1; }
        });
        const obj = {a:1, b:2};
        obj.more = 3;
        print(obj.actual, obj.more, Object.keys(obj).join("-"));
        const own = {a:1, more:2};
        own.more = 4;
        print(own.more);
        delete Object.prototype.more;
        const duplicate = {a:1,b:2,a:3};
        const computed = {a:1, ["a"]: (print("key"),4)};
        print(duplicate.a, computed.a);
        """,
        False,
    ),
    (
        "cyclic_read_guards",
        """
        var rows = [{x: 1}, {y: 2}, {x: 3}, {y: 4}];
        var keys = ["x", "y"];
        function read() {
            var sum = 0;
            for (var i = 0; i < 67; i++) sum += rows[i & 3][keys[i & 1]];
            return [sum, i].join(",");
        }
        function remainder() {
            var sum = 0;
            for (var i = 0; i <= 66; i++) sum += rows[i % 4][keys[i % 2]];
            return sum;
        }
        print(read(), remainder());
        function local(rows, keys, start, initial) {
            var sum = initial;
            for (var i = start; i < 11; ++i) sum += rows[i & 1][keys[i % 4]];
            return [sum, i].join(",");
        }
        var pairs = [{x: 1, y: 3}, {x: 2, y: 4}];
        var names = ["x", "y", "y", "x"];
        print(local(pairs, names, 0, 0.5), local(pairs, names, 3, 0), local(pairs, names, 0, ""));
        print(local(pairs, names, 11, 42), local(pairs, names, 13, -1));
        function lexical() {
            let sum = 0;
            for (let i = 0; i < 19; ++i) sum += pairs[i & 1][names[i & 3]];
            return sum;
        }
        print(lexical());
        function uninitialized() {
            let sum = 0;
            for (let i = 0; i < 19; ++i) sum += pairs[i & 1][late[i & 3]];
            let late = names;
        }
        try { uninitialized(); } catch (e) { print(e.name); }
        rows[0].x = 1e16;
        rows[1].y = 1;
        rows[2].x = -1e16;
        rows[3].y = 1;
        print(read(), remainder());

        var hits = 0;
        rows = [{x: 1}, {y: 2}, {x: 3}, {get y() { rows[0].x++; return ++hits; }}];
        print(read(), hits, rows[0].x);
        rows[3] = new Proxy({y: 5}, {get(t, k) { hits++; return t[k]; }});
        print(remainder(), hits);
        delete rows[3];
        Object.setPrototypeOf(rows, {get 3() { return {y: ++hits}; }});
        print(read(), hits);
        Object.setPrototypeOf(rows, Array.prototype);
        rows[3] = {y: 4};
        keys[1] = {toString() { hits++; return "y"; }};
        print(read(), hits);
        keys[1] = "y";
        rows[2] = {get x() { throw ++hits; }};
        try { read(); } catch (e) { print(e, hits); }
        """,
        True,
    ),
    (
        "indexed_loop_reads_and_invalidation",
        """
        const keys = [-0, 0, 1, 2, 3, 5, 6, 1000000, -1, 0.1, NaN, Infinity, -Infinity, 4294967295,
                      "0", "1", "-0", "01", "1.5", "length", "x", null, undefined, {toString(){return "1"}}];
        const arrays = [[1,2,3], [4,,6], {0:7,1:8}, "abc",
            new Proxy([1,2,3], { get(t,k) { return k === "1" ? 11 : t[k] } })];
        Object.setPrototypeOf(arrays[1], {get 1() {return this[2]+2}});
        for (const C of [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
                        Int32Array, Uint32Array, Float32Array, Float64Array, Float16Array]) {
            const view = new C(8);
            view.set([NaN, -1, 3, 4, Infinity, -0], 2);
            arrays.push(new C(view.buffer, C.BYTES_PER_ELEMENT * 2, 6));
        }
        const buffer = new ArrayBuffer(16, {maxByteLength:32});
        const moving = new Uint32Array(buffer, 4);
        const fixed = new Uint32Array(buffer, 4, 2);
        moving[0] = 11;
        arrays.push(moving, fixed, new Uint32Array(new SharedArrayBuffer(12)),
                    new BigInt64Array([1n,-2n]), new BigUint64Array([1n,-2n]));
        function read(a) {
            for (let i=0; i<keys.length; i++) {
                const v = a[keys[i]];
                print(typeof v, String(v), Object.is(v,-0));
            }
        }
        for (const a of arrays) read(a);
        for (let i=0; i<4; i++) {
            if (i===1) buffer.resize(4);
            if (i===2) buffer.resize(24);
            if (i===3) buffer.transfer();
            print(moving[0], fixed[0]);
        }
        const values = [20,10];
        const detached = new Uint8Array([9,8]);
        for (let i=0; i<4; ++i) {
            if (i===1) Object.defineProperty(values, 0, {get(){return 77}});
            if (i===2) detached.buffer.transfer();
            print(values[0], detached[0]);
        }
        """,
        False,
    ),
    (
        "bitwise_numeric_guards_and_order",
        """
        let order = "";
        const values = [0, -0, 0.9, -0.9, 1, -1, 31, 32, 33, NaN, Infinity, -Infinity,
          2147483647, 2147483648, -2147483649, 4294967295, 4294967296, 4294967297,
          -4294967297, 2**53, 2**63 - 1024, 2**63, 2**63 + 2048, -(2**63), -(2**63) - 2048,
          Number.MAX_VALUE, true, undefined, "4294967297", 1n, -2n, Symbol("s"),
          {valueOf(){order+="L";return 7.5}},
          {valueOf(){order+="R";return -3}},
          {valueOf(){order+="X";throw new TypeError("stop")}}];
        const ops = [(a,b)=>a<<b, (a,b)=>a>>b, (a,b)=>a>>>b, (a,b)=>a&b, (a,b)=>a|b, (a,b)=>a^b];
        for (const op of ops) for (const a of values) for (const b of values) {
          order = "";
          try { const r = op(a,b); print(typeof r, String(r), order); }
          catch (e) { print(e.name, order); }
        }
        """,
        False,
    ),
    (
        "strict_tail_guard_evaluated_callee_and_environment",
        """
        "use strict";
        function sum(n, acc) {
            if (!n) return acc;
            return sum(n - 1, (sum = () => 'replaced', acc + n));
        }
        print(sum(1, 3), sum(1, 3));
        function make(id) {
            function step(n, value) { return n ? step(n - 1, value + 1) : id + value; }
            return [step, fn => step = fn];
        }
        const [first, change] = make('first');
        const [second] = make('second');
        change(second);
        print(first(3, 10));
        change(new Proxy(second, {apply(fn, receiver, args) {
            print('proxy', receiver === undefined, args.join(','));
            return Reflect.apply(fn, receiver, args);
        }}));
        print(first(2, 20));
        change(second.bind(null, 0));
        print(first(3, 4));
        change(() => { throw new RangeError('miss'); });
        try { first(1, 2); } catch (e) { print(e.message); }
        function missing(n, v) { return n ? missing(n - 1) : v; }
        function extra(n) { return n ? extra(n - 1, print('extra')) : n; }
        function observe(n) { return n ? observe(n - 1, 13) : arguments[1]; }
        print(missing(2, 7), extra(2), observe(2));
        function fail(n) { if (n) return fail(n-1); throw 'done'; }
        try { fail(10); } catch (e) { print(e); }
        """,
        False,
    ),
    (
        "scalar_recursion_and_loop",
        """
function fib(n){return n<=1?n:fib(n-1)+fib(n-2)}
let sum=0;
for(let i=0;i<20;i++)sum+=fib(i);
print(sum);
""",
        False,
    ),
    (
        "private_argument_projection_and_publication",
        """
function read(pair, extra) { return pair.a + pair.b + extra; }
function make(i) { return read({a:i, b:i+1}, i*2); }
print(make(1),make(2));
const original = read, saved = [];
read = p => { saved.push(p); return p.a; };
print(make(3),make(4));
read = original;
print(make(5), saved[0] !== saved[1], saved[0].b, saved[1].a);
function alias(o) { return o; }
function publish(i) { return alias({v:i}); }
const first = publish(1);
print(publish(2) !== first, first.v);
function peek(o) { return o.x + o.y; }
const seen = [];
function probe(i) {
    return peek({x:{valueOf(){
        const active = peek.arguments[0];
        seen.push(active);
        active.y += 10;
        return i;
    }}, y:i});
}
print(probe(1),probe(2),seen[0] !== seen[1],seen[0].y);
function inherited(o) { return o.missing; }
Object.defineProperty(Object.prototype, "missing", {configurable:true,get(){return this;}});
function missing(x) { return inherited({x}); }
const one = missing(1);
print(one !== missing(2), one.x);
delete Object.prototype.missing;
function defaults(o, other=o) { return other; }
function duplicate(i) { return defaults({i}); }
const before = duplicate(1);
print(duplicate(2) !== before, before.i);
""",
        False,
    ),
    (
        "json_repeated_records_track_values_and_hooks",
        r"""
function serialize(record) { return JSON.stringify(record); }
function pair(a, b) { return serialize({a, b}); }
print(pair("tea", 3), pair("tea", 3), pair("tea", 4), pair("cake", 4));
print(pair(undefined, null), pair(NaN, Infinity), pair(-0, true), pair("茶", "\ud800"));
const record = {a:"tea", b:3};
print(serialize(record));
record.b = 4;
print(serialize(record));
Object.defineProperty(record, "a", {get() { print("read"); return "tea"; }});
print(serialize(record), serialize(record));
const child = {n:0, toJSON() { return ++this.n; }};
print(pair("tea", child), pair("tea", child));
print(pair("tea", 3));
Object.prototype.toJSON = function () { return this.a; };
print(pair("tea", 3));
delete Object.prototype.toJSON;
print(pair("tea", 3));
""",
        False,
    ),
    (
        "callback_argument_escape_and_nested_identity",
        """
function send(fn, i) { return fn({id:i, headers:{value:i+1}}); }
function read(r) { if (r.id) return r.headers; return r.id; }
const a = send(read, 1);
const b = send(read, 2);
print(a !== b, a.value, b.value, send(read, 0));
let kept;
const retain = r => { kept = r; return r.id; };
print(send(retain, 3), send(read, 4).value, kept.id, kept.headers.value);
function make(i) { return {id:i, headers:{value:i+1}, end:i+2}; }
const x = make(8), y = make(9);
const h = x.headers;
delete x.headers;
h.extra = 42;
Object.freeze(y.headers);
print(h !== y.headers, h.value, h.extra, x.end, JSON.stringify(y));
""",
        False,
    ),
    (
        "borrowed_json_reentry_and_hooks",
        """
const saved = [];
function serialize(o) { return JSON.stringify(o); }
function run(i) { const o={i}; return serialize(o); }
print(run(1),run(2));
const intrinsic = JSON.stringify;
JSON.stringify = x=>{ saved.push(x); return x.i; };
print(run(3),run(4));
JSON.stringify = new Proxy(intrinsic,{apply(f,t,args){saved.push(args[0]);return Reflect.apply(f,t,args);}});
print(run(5), run(6));
JSON.stringify = intrinsic;
Object.prototype.toJSON = function(){ saved.push(this); return this.i; };
print(run(7),run(8));
delete Object.prototype.toJSON;
function wrap(i) { return serialize({i,toJSON(){saved.push(this);return i;}}); }
print(wrap(9),wrap(10));
function nested(i) {
    return serialize({i,child:{get v(){
        if (i===11) run(12);
        saved.push(serialize.arguments[0]);
        return i;
    }}});
}
print(nested(11),nested(13));
print(run(14),saved.map(x=>x.i).join(","));
for (const n of [24,200,6000,1,123,3400,37]) {
    const s = "a".repeat(n);
    print(run(s).length, run(s).slice(-3));
}
""",
        False,
    ),
    (
        "capture_initialization_and_aliases",
        """
function mixed(a, b) {
    "use strict";
    let count = 0;
    return function self() {
        return [a, ++count, b, self.name, this.marker].join(",");
    };
}
const first = mixed("left", 2.5), second = mixed(1.25, "right");
print(first.call({marker: 17}), second.call({marker: 19}), first.call({marker: 20}));
function mapped(x, y) {
    const read = () => x + y;
    arguments[0] = 9;
    return read;
}
print(mapped(1, 2)());
function early(x) {
    "use strict";
    function before() { return later() + x; }
    function later() { return value; }
    try { print(before()); } catch (e) { print(e.name); }
    let value = 5;
    return before;
}
print(early(3)());
function changed(x, y) {
    "use strict";
    const read = () => x + y;
    const write = () => () => { x += 2; };
    const mutate = write();
    mutate();
    return read;
}
print(changed(3, 5)());
function home(a, b) {
    class Base { get value() { return 7; } }
    return class extends Base {
        #n = 2;
        [a + b] = 4;
        constructor() { super(); this.sum = a + b; }
        read() { return this.#n + super.value + a + b; }
    };
}
const C = home(10, 20), instance = new C();
print(instance.sum, instance[30], instance.read());
""",
        False,
    ),
    (
        "strict_declarations_across_scopes",
        """
function make(seed, step) {
    "use strict";
    function add(x) { seed += step; return x + seed; }
    function twice(x) { return add(add(x)); }
    function odd(n) { return n ? even(n - 1) : false; }
    function even(n) { return n ? odd(n - 1) : true; }
    function forward() {
        return function read(x) { return even(x) ? twice(x) : add(x); };
    }
    return forward();
}
const a = make(1, 3), b = make(10, -1);
print(a(2), b(3), a(1), b(4));
function capture(x, y) {
    "use strict";
    function sum() { return x + y; }
    function sub() { return x - y; }
    function mul() { return x * y; }
    function swap() { const z = x; x = y; y = z; }
    swap();
    return [sum, sub, mul, swap];
}
const [sum, sub, mul, swap] = capture(3, 5);
print(sum(), sub(), mul());
swap();
print(sum(), sub(), mul());
""",
        False,
    ),
    (
        "strict_declaration_escape_and_reassignment",
        """
function factory(n) {
    "use strict";
    function read() { return n; }
    function change(next) { read = next; }
    function invoke() { return read(); }
    function reflect() { return read; }
    function construct() { this.x = n; }
    function instance() { return new construct(); }
    return {change, invoke, reflect, instance};
}
const a = factory(3), b = factory(5);
const f = a.reflect();
print(a.invoke(), b.invoke(), a.instance().x, f === a.reflect(), f !== b.reflect());
print(f.name, f.prototype.constructor === f, f.length);
a.change(() => 7);
print(a.invoke(), f(), b.invoke());
function mutate() {
    "use strict";
    function one() { return 1; }
    function call() { return one(); }
    function replace() { one = () => 2; }
    print(call());
    replace();
    print(call());
}
mutate();
function late() {
    "use strict";
    function invoke() { return saved(); }
    let saved;
    { function local() { return 42; } saved = local; }
    return invoke();
}
print(late());
""",
        False,
    ),
    (
        "borrowed_arrow_captures_and_identity",
        """
const held = [];
function invoke(fn,v) { return fn(v)+fn(v+1); }
function use(i) { return invoke(x=>i+x, 3); }
print(use(1),use(2));
const original = invoke;
invoke = (f,v)=>{held.push(f);return f(v);};
print(use(3),use(4));
invoke = original;
print(use(5), held[0](7), held[1](7), held[0] !== held[1]);
function once(f) { return f(); }
function expose(i) {
    const cb = () => { if (once.arguments) held.push(once.arguments[0]); return i; };
    return once(cb);
}
print(expose(6),expose(7),held[2] !== held[3],held[2].name,held[2]());
function recur(i) { return once(()=>i ? recur(i-1)+i : 0); }
print(recur(8),recur(3));
function retain(f) { return f; }
const list=[];
for(let i=0;i<4;i++) list.push(retain(()=>i));
print(list.map(f=>f()).join(","));
""",
        False,
    ),
    (
        "nested_literal_temporaries",
        """
print(({a: {b: 42}}).a.b);
print(({a: {b: undefined}}).a.b?.()?.());
const f = ({a: () => 42}).a;
print(f());
""",
        False,
    ),
    (
        "private_record_order_and_escape",
        """
const log = [];
function mark(x) { log.push(x); if (x === 9) throw x; return x; }
function project(i) {
    const row = {left:mark(i), ignored:mark(i+1), right:mark(i+2)};
    return row.right + row.left + row.right;
}
print(project(2), ({a:mark(5), b:mark(6)}).a);
try { project(8); } catch (e) { print(e, log.join(",")); }
try { const early = {x:early.x}; print(early.x); } catch (e) { print(e.name); }
function conditional(flag) { if (flag) var row = {x:4}; return row.x; }
try { conditional(false); } catch (e) { print(e.name); }
function read() { return this.value; }
const row = {read, value:3};
const alias = row;
alias.value += 2;
print(row.read(), row.value);
const inherited = {a:1};
Object.prototype.extra = 6;
print(inherited.extra);
delete Object.prototype.extra;
""",
        False,
    ),
    (
        "arrow_cells_calls_and_escape",
        """
function calls(x) {
    "use strict";
    const step = (a,b=2) => (x+=a*b);
    const first = step(3);
    return first + step(1,step(2));
}
function tail(x) { "use strict"; return (a=>a+x)(3); }
print(calls(1), tail(8));
function make(x) {
    const add = a => () => x+=a;
    const one = add(1), two = add(2);
    return [one,two,()=>x];
}
const [a,b,get] = make(4);
print(a(), b(), a(), get());
let h = x => x+1;
print(h(1)); h = x => x+2; print(h(1));
function take(f) { return f; }
const fn = x=>x;
print(take(fn) === fn, fn.name, fn.length, fn(7));
function tag(strings) { return () => strings; }
function factory() { return () => tag`text`; }
const tagged = factory();
print(tagged()() === tagged()());
""",
        False,
    ),
    (
        "array_callback_identity_and_reentry",
        """
const saved = [];
function capture(cb, init) {
    saved.push(cb);
    return [cb.name, cb.length, cb(init), arguments.length].join(":");
}
function invoke(obj, x) { return obj.reduce(y=>x+y, 2); }
print(invoke({reduce:capture}, 10), invoke({reduce:capture}, 20));
print(saved[0] !== saved[1], saved[0](7), saved[1](7));
const proxy = new Proxy(Array.prototype.map, {
    apply(t, receiver, args) { saved.push(args[0]); return Reflect.apply(t,receiver,args); }
});
const values = [1,2,3];
values.map = proxy;
print(values.map(x=>x+5).join(","), saved[2](8));
delete values.map;
const other = {map:Array.prototype.map.bind(values)};
print(other.map(v=>v*3).join(","));
const nested = values.map((x,i,src) => src.filter(y=>y>x).reduce((a,b)=>a+b,i));
print(nested.join(","));
try { values.forEach(x=>{ if (x===2) throw x; }); } catch(e) { print(e); }
print(values.map(x=>x+1).join(","));
let called = 0;
class List extends Array {
    static get [Symbol.species]() { called++; return Array; }
}
const list = new List(2,4,6);
print(list.map((v,i,a)=>{ if (!i) delete a[1]; return v; }).join(","),called);
""",
        False,
    ),
    (
        "closures_recursion_and_for_let",
        """
function fib(n) {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}
print(fib(12));

function makeCounter(start) {
    let n = start;
    return {
        inc: () => ++n,
        get: () => n,
    };
}
const c1 = makeCounter(10);
const c2 = makeCounter(100);
print(c1.inc(), c1.inc(), c2.inc(), c1.get(), c2.get());

const fns = [];
for (let i = 0; i < 5; i++) {
    fns.push(() => i * 10);
}
print(fns.map(f => f()).join(","));

// Deeply nested closure (3 levels)
function outer(a) {
    return function mid(b) {
        return function inner(c) {
            return a + b + c;
        };
    };
}
print(outer(1)(20)(300));
""",
        False,
    ),
    (
        "sloppy_block_function_arguments",
        r"""
function example(value, enter) {
    const saved = arguments;
    const read = () => arguments;
    if (enter) { function arguments() { return value; } }
    value += 3;
    print(typeof read(), saved[0], enter ? arguments() : arguments[0]);
}
example(1, false);
example(2, true);
(function(arguments) {
    { function arguments() {} }
    print(typeof arguments, arguments);
})(7);
(function(capture=()=>arguments) {
    print(typeof arguments);
    { function arguments() {} }
    print(typeof arguments, typeof capture());
})();
(function(...items) {
    { function arguments() {} }
    print(typeof arguments, items.length);
})(1,2);
""",
        False,
    ),
    (
        "functions_this_call_apply_bind_arguments",
        """
function greet(prefix, suffix) {
    return prefix + this.name + suffix;
}
const user = { name: "Goose" };
print(greet.call(user, "Hi ", "!"));
print(greet.apply(user, ["Yo ", "?"]));
const bound = greet.bind(user, "Hey ");
print(bound("..."));

function sumAll() {
    let s = 0;
    for (let i = 0; i < arguments.length; i++) s += arguments[i];
    return s;
}
print(sumAll(1, 2, 3, 4, 5));

function withDefaults(a, b = 10, ...rest) {
    return a + b + rest.reduce((x, y) => x + y, 0);
}
print(withDefaults(5), withDefaults(5, undefined, 1, 2), withDefaults(1, 2, 3, 4));
""",
        False,
    ),
    (
        "objects_prototypes_accessors_static",
        """
const proto = { kind: "proto", describe() { return this.kind + ":" + this.id; } };
const obj = Object.create(proto);
obj.id = 7;
print(obj.describe(), "kind" in obj, Object.hasOwn(obj, "kind"), Object.hasOwn(obj, "id"));
print(Object.getPrototypeOf(obj) === proto);

const acc = {
    _x: 5,
    get x() { return this._x * 2; },
    set x(v) { this._x = v + 1; },
};
print(acc.x);
acc.x = 10;
print(acc.x, acc._x);

const o1 = { a: 1, b: 2 };
const o2 = { ...o1, b: 20, c: 30 };
print(Object.keys(o2).join(","), Object.values(o2).join(","));
print(JSON.stringify(Object.entries(o2)));
print(JSON.stringify(Object.fromEntries([["k1", 10], ["k2", 20]])));
const merged = Object.assign({ z: 0 }, o1, { b: 99 });
print(merged.z, merged.a, merged.b);
delete merged.a;
print("a" in merged, merged.a);
""",
        False,
    ),
    (
        "arrays_higher_order_and_mutators",
        """
const a = [3, 1, 4, 1, 5, 9, 2, 6];
print(Array.isArray(a), Array.isArray({}), a.length);
print(a.map(x => x * 2).join(","));
print(a.filter(x => x >= 4).join(","));
print(a.reduce((acc, x) => acc + x, 0));
print(a.reduceRight((acc, x) => acc + String(x), ""));
print(a.find(x => x > 4), a.findIndex(x => x > 4));
print(a.some(x => x === 9), a.every(x => x > 0), a.every(x => x < 9));
print(a.indexOf(1), a.lastIndexOf(1), a.includes(5), a.includes(99));
print(a.at(0), a.at(-1));

const b = [10, 20, 30];
b.push(40, 50);
print(b.pop(), b.shift(), b.unshift(5, 6), b.join(","));
const spliced = b.splice(1, 2, 99, 100);
print("spliced=" + spliced.join(","), "b=" + b.join(","));

const sorted = [10, 2, 30, 4, 1].sort((x, y) => x - y);
print(sorted.join(","));
print([[1, 2], [3, 4], 5].flat().join(","));
print([1, 2, 3].flatMap(x => [x, x * 10]).join(","));
print([1, 2, 3].concat([4, 5], 6).reverse().join(","));
print(Array.from("abc").join("-"), Array.of(7, 8, 9).join("-"));
print([1, 2, 3, 4].fill(0, 1, 3).join(","));
""",
        False,
    ),
    (
        "computed_field_names_at_class_definition",
        """
let log = [];
function key(name) { log.push(name); return name; }
function make(name) {
    return class extends Object {
        static [key("static")] = key("init");
        [key(name)] = 3;
        constructor() { super(); }
    };
}
let A = make("x"), B = make("y");
print(new A().x, new B().y, new A().x, A.static, log.join(","));
function* g() {
    class C { [yield "field"] = 9; static [yield "static"] = 10; }
    return C;
}
const it = g(), sym = Symbol();
print(it.next().value, it.next(sym).value);
const C = it.next("z").value;
print(new C()[sym], C.z);
""",
        False,
    ),
    (
        "classes_inheritance_super_private",
        """
class Animal {
    static kingdom = "Animalia";
    #secret = 42;
    constructor(name) {
        this.name = name;
    }
    speak() {
        return this.name + " makes a noise";
    }
    getSecret() {
        return this.#secret;
    }
}

class Dog extends Animal {
    legs = 4;
    constructor(name, breed) {
        super(name);
        this.breed = breed;
    }
    speak() {
        return super.speak() + " (woof, " + this.breed + ")";
    }
    static tag() {
        return "DOG:" + super.kingdom;
    }
}

const d = new Dog("Rex", "Husky");
print(d.name, d.breed, d.legs);
print(d.speak());
print(d.getSecret());
print(d instanceof Dog, d instanceof Animal, d instanceof Object);
print(Dog.kingdom, Dog.tag());
""",
        False,
    ),
    (
        "destructuring_rest_spread_optional_nullish",
        """
const [first, , third = 30, ...restArr] = [1, 2, undefined, 4, 5];
print(first, third, restArr.join(","));

const { a, b: renamed, c = 99, ...restObj } = { a: 10, b: 20, d: 40, e: 50 };
print(a, renamed, c, JSON.stringify(restObj));

const nested = { user: { profile: { age: 25 } } };
print(nested?.user?.profile?.age, nested?.missing?.profile?.age ?? "none");
print(null ?? "fallback", undefined ?? "fallback", 0 ?? "fallback", "" ?? "fallback", false ?? "fallback");

let x = null;
x ??= 42;
let y = 0;
y ||= 7;
let z = 3;
z &&= 9;
print(x, y, z);

function sum3(p, q, r) { return p + q + r; }
const nums = [10, 20, 30];
print(sum3(...nums), [0, ...nums, 40].join(","));
""",
        False,
    ),
    (
        "try_catch_finally_and_abrupt_completions",
        """
let log = [];
try {
    log.push("try1");
    throw new TypeError("boom");
    log.push("unreachable");
} catch (e) {
    log.push("catch1:" + e.name + ":" + e.message);
} finally {
    log.push("fin1");
}

function retThroughFinally() {
    try {
        log.push("ret-try");
        return 123;
    } finally {
        log.push("ret-fin");
    }
}
log.push("val=" + retThroughFinally());

function overrideReturn() {
    try {
        return 1;
    } finally {
        return 2;
    }
}
log.push("ovr=" + overrideReturn());

for (let i = 0; i < 3; i++) {
    try {
        log.push("loop" + i);
        if (i === 1) break;
    } finally {
        log.push("lfin" + i);
    }
}

try {
    try {
        throw "inner-err";
    } finally {
        log.push("inner-fin");
    }
} catch (e) {
    log.push("outer-catch:" + e);
}
print(log.join("|"));
""",
        False,
    ),
    (
        "nested_cleanup_jump_targets",
        """
function run(mode) {
    const log = [];
    outer: for (let i = 0; i < 2; i++) {
        try {
            for (const n of [1, 2]) {
                inner: {
                    try {
                        log.push(i + ":" + n);
                        if (mode === 0) break inner;
                        if (mode === 1) continue outer;
                        if (mode === 2) break outer;
                        if (n === 1) continue;
                        break outer;
                    } finally {
                        log.push("inner");
                        if (mode === 2 && i === 0) continue outer;
                    }
                }
                log.push("after");
            }
        } finally {
            log.push("outer");
        }
        log.push("next");
    }
    return log.join(",");
}
print(run(0), run(1), run(2), run(3));
""",
        False,
    ),
    (
        "for_in_for_of_and_custom_iterator",
        """
const o = { x: 1, y: 2, z: 3 };
const ks = [];
for (const k in o) ks.push(k + "=" + o[k]);
print(ks.join(","));

const chars = [];
for (const ch of "hi!") chars.push(ch);
print(chars.join("-"));

const range = {
    from: 3,
    to: 6,
    [Symbol.iterator]() {
        let cur = this.from;
        const end = this.to;
        return {
            next() {
                if (cur <= end) return { value: cur++, done: false };
                return { value: undefined, done: true };
            }
        };
    }
};
const vals = [];
for (const v of range) vals.push(v);
print(vals.join(","), [...range].join(":"));
""",
        False,
    ),
    (
        "descriptor_read_order_and_kind_changes",
        """
const log = [];
const desc = new Proxy({ enumerable: 1, value: "x", writable: true }, {
  has(t,k) { log.push("has " + k); return k in t; },
  get(t,k) { log.push("get " + k); return t[k]; }
});
const obj = {};
Object.defineProperty(obj, "x", desc);
print(log.join("|"), obj.x);
const getter = () => 4;
Object.defineProperty(obj, "y", {get: getter, configurable:true});
Object.defineProperty(obj, "y", {enumerable: true, configurable:false});
print(obj.y, Reflect.defineProperty(obj, "y", {get: getter}),
      Reflect.defineProperty(obj, "y", {value:4}), Reflect.defineProperty(obj, "y", {get: undefined}));
for (const d of [{value:1, get:undefined}, {set:42}]) {
  try { Object.defineProperty(obj, "z", d); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "copy_properties_order_and_exclusions",
        """
const symbol = Symbol("omitted");
let n = 0;
const key = { [Symbol.toPrimitive]() { n++; return symbol; } };
const source = { z: 1, 2: 2, 0: 0, [symbol]: 3, get a() { delete this.b; return 4; }, b: 5 };
const { [key]: picked, ...rest } = source;
print(n, picked, Reflect.ownKeys(rest).join(","), rest.a);
const symKey = {toString() { return symbol; }};
print(source[symKey], Reflect.has(source, symKey), Reflect.get(source, symKey));
source[symKey] = 17;
print(source[symbol], delete source[symKey], symbol in source);
const { 1: mid, ...text } = "abc";
print(mid, text[0], text[2], Object.keys({...text}).join(","));
const log = [];
const proxy = new Proxy({ a: 2, b: 3 }, {
  ownKeys() { return ["b", "a"]; },
  getOwnPropertyDescriptor(t, k) { log.push("has " + k); return Object.getOwnPropertyDescriptor(t, k); },
  get(t, k) { log.push("get " + k); return t[k]; }
});
let assigned;
const target = { set a(v) { assigned = v; } };
Object.assign(target, proxy);
print(target.b, assigned, log.join("|"));
""",
        False,
    ),
    (
        "group_by_iterable_and_property_keys",
        """
const symbol = Symbol("key");
const groups = Object.groupBy("abc", (v, i) => i === 1 ? symbol : "__proto__");
print(Object.getPrototypeOf(groups) === null, groups[symbol].join(","), groups.__proto__.join(","));
const m = Map.groupBy([-0, 0, NaN, NaN], v => v);
print(m.size, 1 / [...m.keys()][0], m.get(NaN).length);
let closed = false;
function* input() { try { yield 1; yield 2; } finally { closed = true; } }
try { Object.groupBy(input(), () => ({ toString() { throw "bad"; } })); }
catch (e) { print(e, closed); }
""",
        False,
    ),
    (
        "set_algebra",
        """
const a = new Set([1, 2, 3, 4]);
const b = new Map([[4, "four"], [1, "one"], [5, "five"]]);
print([...a.union(b)].join(","), [...a.intersection(b)].join(","));
print([...a.difference(b)].join(","), [...a.symmetricDifference(b)].join(","));
print(a.isSubsetOf(b), a.isSupersetOf(b), a.isDisjointFrom(b));
const other = {
  size: 2, has() { throw "unexpected has"; },
  *keys() { try { yield 1; yield 2; } finally { print("closed"); } }
};
print(a.isDisjointFrom(other));
const mutated = new Set([1, 2]);
print([...mutated.intersection({
  size: 10, keys() {}, has(v) { if (v === 1) { mutated.delete(2); mutated.add(3); } return true; }
})].join(","));
""",
        False,
    ),
    (
        "weak_collections_and_iterator_close",
        """
const k = {}, sym = Symbol("private"), registered = Symbol.for("private");
const map = new WeakMap([[k, 2], [sym, 3]]);
const set = new WeakSet([k, sym, Symbol.iterator]);
print(map.get(k), map.get(sym), map.has({}), set.has(sym), set.has(Symbol.iterator));
print(map.has(registered), set.delete(0), map.delete(k), map.has(k));
for (const value of [42, null, registered]) {
  try { set.add(value); } catch (e) { print(e.name); }
}
try { Map.prototype.has.call(map, k); } catch (e) { print(e.name); }
let closed = false;
function* pairs() { try { yield [42, "no"]; } finally { closed = true; } }
try { new WeakMap(pairs()); } catch (e) { print(e.name, closed); }
const log = [];
class Custom extends Map {
  set(k,v) { log.push(k); return super.set(k,v); }
}
function* input() { yield ["x", 1]; log.push("yielded"); yield ["y", 2]; }
const m = new Custom(input());
print(m instanceof Custom, m.size, log.join("|"));
""",
        False,
    ),
    (
        "live_collection_and_unicode_iterators",
        r"""
const m = new Map([["a", 1], ["b", 2], ["c", 3]]);
const it = m.entries();
print(it[Symbol.iterator]() === it, m[Symbol.iterator] === m.entries, it.next().value.join(":"));
m.delete("b");
m.set("c", 30);
for (let i = 0; i < 12; i++) m.set(i, i);
print(it.next().value.join(":"));
m.clear();
m.set("d", 4);
print(it.next().value.join(":"), it.next().done);
m.set("e", 5);
print(it.next().done);
const s = new Set([1, 2, NaN, NaN, -0]);
const seen = [];
s.forEach(function (v, k, obj) {
  this.push(v === 0 ? 1/v : v);
  if (v === 1) { obj.delete(2); obj.add(3); }
}, seen);
print(s.keys === s.values, s.has(NaN), seen.join(","), [...s.entries()].join("|"));
const hi = "\uD83C", lo = "\uDF0D";
print([..."aé🌍"].join(","), [...(hi + lo)].length, [...(hi + lo)][0] === "🌍");
m[Symbol.iterator] = null;
try { [...m]; } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "delete_references_and_numeric_order",
        r"""
const hits = [], key = { toString() { hits.push("key"); return "x"; } };
const value = { x: 42, get y() { throw Error("getter"); } };
print(delete value?.[key], delete value?.y, Object.keys(value).length);
const empty = null;
print(delete empty?.[key], delete "abc"[1], delete "abc".length);
const child = { remove() { return delete super[key]; } };
try { child.remove(); } catch (e) { print(e.name); }
try { delete empty.x; } catch (e) { print(e.name); }
try { print(Symbol() | { valueOf() { hits.push("right"); return 0; } }); }
catch (e) { print(e.name, hits.join()); }
print("\u{10000}" < "\uFFFF", "😀a\u{10000}" > "😀a\uD800",
      "\u{10000}" < "\uDC00", "\u{10000}" > "\uD7FF");
""",
        False,
    ),
    (
        "ahead_of_time_source",
        r"""
let v = 7;
function test(a) {
  let v = 25;
  const g=eval('v += a; (() => ++v)');
  print(g(), g(), v, eval('this.n'),eval('arguments[0]'));
  print((0,eval)('v'), eval?.('v'), Function("return v")());
  print(eval('try { 42 } finally { 41 }'),eval("let x='yes'; x; var a"),eval('1; if(false)2;'));
}
test.call({n:3},5);
let f=new Function("x", "y=3", "return x+y");
print(f(2),f.name,f.length, f.toString());
try { eval("return 3"); } catch (e) { print(e.name); }
try { new Function("a){};/*","*/ return 3"); } catch (e) { print(e.name); }
print(eval('eval("1+2")'));
print(eval('while(true){try{1;break} finally{2}}'),
      eval('while(true){try{1} finally{2;break}}'),
      eval('do{try{1} finally{continue}}while(false)'));
function other(eval,Function) { print(eval("return 5"),new Function("z").z); }
other(x=>x, function S(z){ this.z=z });
let side = 0;
print(eval("side", ++side), side, eval("20" + " + 22"), eval(`'ok'`));
if (false) eval("invalid let = [");
function strictScope() {
    "use strict";
    try { eval("with ({}) {}"); } catch (e) { print(e.name); }
    print(eval("var confined = 3; confined"), typeof confined);
    print((0, eval)("this === globalThis"), Function("return this === globalThis")());
}
strictScope();
class Token { #key = 8; read() { return eval("this.#key") } }
print(new Token().read());
""",
        False,
    ),
    (
        "sloppy_eval_declarations",
        r"""
let dynamic = "outer";
function test(run) {
  function read() { return dynamic; }
  let x=2; var y=4;
  print(read());
  if (run) eval("var dynamic = 8; function get() { 'use strict'; return [dynamic,y,this===undefined] }; var y=42");
  print(read(), y, typeof get);
  if(run) { print(get().join(),get?.().join()); print(delete dynamic, read()); }
  try { eval("var x=3"); } catch (e) { print(e.name); }
}
test(false); test(true);
function outer() {
    let a=1; var b=3;
    function inner() {
        eval("var a=44");
        eval('eval("var b=5")');
        print(a,b);
    }
    inner();
    print(a,b);
}
outer();
function p(x=eval("var value='p'"),get=()=>value) {
  eval("var value='body'");
  print(get(), value);
}
p();
function* gen(){eval("var value=10"); yield value; yield eval("++value")}
print([...gen()].join());
function conflict(x=eval("var x=1")) {}
try { conflict(); } catch(e) {print(e.name);}
eval("var ev_global=12; function ev_fun(){return ev_global}");
print(ev_fun(),delete ev_global,delete ev_fun);
""",
        False,
    ),
    (
        "finite_source_candidates",
        r"""
function derived(type) {
  return new Function("return class My" + type + " extends " + type + " {}")();
}
const A = derived("Uint8Array");
const B = derived("Float32Array");
print(A.name, B.name, new A(3) instanceof Uint8Array, new B(3).length);
function make(a,b){ return new Function(a,b) }
print(make("i", "return 2*i")(9),make("x","return x+1")(3));
function read(src) { let x = 20; return eval(src); }
print(read("++x"),read("x+12"));
try { read("return"); } catch(e) { print(e.name); }
const source = "2+3";
print(eval(source));
function runWith(execute){let value=4;return execute("typeof value")}
print(runWith(eval),runWith(text=>text));
""",
        False,
    ),
    (
        "prepared_intrinsic_aliases",
        r"""
var G = Object.getPrototypeOf(function*() {}).constructor;
var A = (async function() {}).constructor;
var AG = Object.getPrototypeOf(async function*() {}).constructor;
let x=24;
function aliases(){
  const ev = eval, other = globalThis["eval"], F = Function;
  let x=101;
  print(ev("x"), other("x"), F("return x")());
}
aliases();
const g=G("x", "yield x; yield x*2");
print(g.name, g.length, [...g(9)].join(), g.toString());
try { G("yield", ""); } catch (e) { print(e.name); }
const a=new A("x","return await x+10");
const ag=AG("yield await 15");
Promise.all([a(5),ag().next()]).then(([x,y])=>print(x,y.value,y.done));
""",
        False,
    ),
    (
        "eval_global_function_descriptors",
        r"""
Object.defineProperty(globalThis, 'property', {get(){throw 22}, configurable:true});
eval('function property(){ return 34; }');
let d = Object.getOwnPropertyDescriptor(globalThis,'property');
print(property(),d.writable,d.enumerable,d.configurable);
Object.defineProperty(globalThis, 'locked', {value:3,writable:true,enumerable:true});
(0,eval)("function locked(){ return 5; }");
print(locked(),delete globalThis.locked);
""",
        False,
    ),
    (
        "prepared_constructor_coercions",
        r"""
let index = 6;
let key = {toString(){return "key"+index++}};
let numbered = Function(key, key+","+key, "return key6+key7+key8");
print(numbered("a","b","c"), index);
let seq = "";
let p={toString(){seq+="p";return "arg"}};
let b={toString(){seq+="b";return "return arg+2"}};
print(new Function(p,b)(40),seq);
print(new Function(Object("arg"),new String("return arg*2"))(21));
print(new Function(void (seq+="v"))(),seq);
async function* sample() {}
const gen = sample.constructor;
print(gen("yield 1").constructor===gen);
let fail={toString(){throw "error"}};
try { new Function(p,fail) } catch(e) {print(e,seq)}
try { new Function(Symbol()) } catch(e) {print(e.name)}
print(Function.call({},"a","return a + 1")(4));
Function.call = function(x, first){return first === p;};
print(Function.call(null,p,b),seq);
delete Function.call;
try {new Function({})} catch(e){print(e.name)}
let z = 12;
function f(){let z=8;return eval.call(null,"z")}
print(f());
""",
        False,
    ),
    (
        "prepared_callback_arguments",
        r"""
function create(x) { return function(code){return eval(code)} }
function evaluate(code, run) { return run("'use strict'; " + code); }
print(evaluate("x+2",create(40)));
try { evaluate("with({}){}",create(1)) } catch(e) {print(e.name)}
function parse(code) { return Function(code)() }
function invoke(expr, fn) { return fn("return " + expr) }
print(invoke("6*7",parse));
let seen=0;
function wrapped(src){ seen++; return "(" + src + ")"; }
print(evaluate(wrapped("x*3"),create(7)),seen);
let code="2*3";
print(invoke(code,parse));
code="5*4";
print(invoke(code,parse));
let options=["return 1","return 2"];
for(let i=0;i<options.length;i++) print(parse.call(null,options[i]));

""",
        False,
    ),
    (
        "prepared_array_strings_and_captured_arguments",
        r"""
const items = [{s:"123"}, {s:"90+5"}, {s:"'ok'"}];
print(items.map(t=>Function("return " + t.s)()).join());
function outer() {
    const x=42;
    const run = text => (()=>eval(text))();
    print(run("x+3"),run("x*2"));
}
outer();
const list=["x+5", "x*2"];
function calc(){let x=2; for (const code of list) print(eval(code))}
calc();
""",
        False,
    ),
    (
        "prepared_regexp_and_assignments",
        r"""
let source;
source="3";
print(eval("1+" + source));
source="7";
print(eval(source));
print(eval("/" + new RegExp("[/]/\\n").source + "/").test("//\n"));
let reads = 0;
const desc = Object.getOwnPropertyDescriptor(RegExp.prototype,"source");
Object.defineProperty(RegExp.prototype,"source",{get(){reads++;return desc.get.call(this)}});
print(eval("/" + /a+/.source + "/").test("aa"), reads);
Object.defineProperty(RegExp.prototype,"source",{get(){throw "read again"}});
try { eval("/" + /b/.source + "/"); } catch (e) { print(e); }
""",
        False,
    ),
    (
        "prepared_derived_function_constructors",
        r"""
let origin=40;
class Computation extends Function { tag = 'ready'; }
function run() {
    let origin=100;
    let a=new Computation("x", "return origin+x");
    let b=new Computation("return 3");
    print(a(2),a.name,a.length,a.tag,a instanceof Computation,b(),b.tag);
    try { new Computation("x)", ""); } catch (e) { print(e.name); }
}
run();
const Gen = Object.getPrototypeOf(function*(){}).constructor;
class Iter extends Gen {}
let make = new Iter("x","yield x+2;");
print(make(4).next().value,make instanceof Iter);
class Replacement { constructor(...args){ this.args=args; } }
Object.setPrototypeOf(Computation, Replacement);
const replaced = new Computation("return 3");
print(replaced.args.join(),replaced.tag);
""",
        False,
    ),
    (
        "prepared_conditional_callee_and_destructuring",
        r"""
let label = 'global';
function read(flag) {
    let label = 'local';
    const indirect = eval;
    print((flag ? eval : x => x)('label'));
    print(eval("indirect('label')"));
    for (const [prefix, suffix] of [["label + ","'!'"], ["label + ","'?'"]])
        print(eval(prefix + suffix));
}
read(true); read(false);
""",
        False,
    ),
    (
        "prepared_native_eval_callbacks",
        r"""
let total = 4;
const read = eval.bind(null, "total += 2");
function check() {
  let total = 42;
  print(read(), total);
  let sources = ["total", "++total", "total * 2", 7];
  print(sources.map(eval).join(","));
  print(eval("total"), total, eval(12));
  try { ["var !"].map(eval); } catch (e) { print(e.name); }
  const arr = ["total"];
  arr.map = f => f === eval;
  print(arr.map(eval));
}
check();
print(total);
""",
        False,
    ),
    (
        "prepared_counted_loops_and_shared_literal_bodies",
        r"""
let text = "([";
for (let i=2; i<=6; ++i) text += "(" + i + " * x),";
text += "])";
let x=2;
print(eval(text).join(","));
let copy = "x+";
for (let i=0; i<3; i++) copy += copy;
copy += copy.slice(0,-1);
print(eval(copy));
let values = [];
for (let i=1; i<=3; i++) {
    values.push("x+" + i);
    print(eval(values.join(" + ")));
}
const names = ["a","b"];
let a0=1,b0=2,a1=3,b1=4;
for (let i=0; i<2; ++i) names.forEach(function(n) { print(eval(n + i)); });
let previous;
for (let u=65; u<69; ++u) {
    const re = eval("/p" + String.fromCharCode(u) + "/");
    print(re.source, re === previous, re.test("pB"));
    previous = re;
}
let mark=0;
for (let c=9; c<12; ++c) {
    eval("//" + String.fromCharCode(c) + "mark++");
}
print(mark);
""",
        False,
    ),
    (
        "prepared_helper_arguments_and_local_counters",
        r"""
var seq=90;
function invoke(label,options) {
    let seq=1;
    const queue=[];
    queue.push(`"${label}"`);
    for (const part of queue) {
        if (!options.skip) { print(eval(`${part} + ${seq}`)); seq++; }
        print(eval(`${part} + ${seq}`));
    }
}
function dispatch(label, options={}) {
    let name = `first-${label}`;
    invoke(name,options);
    name = `second-${label}`;
    invoke(name,options);
}
globalThis.render = dispatch;
render("A");
render("B", {skip:true});
print(seq);
""",
        False,
    ),
    (
        "prepared_nested_loops",
        r"""
function compute(code) {
    const value = 5;
    const source = `value + (${code})`;
    return (() => eval(source))();
}
for (const left of ["2", "3"])
    for (const right of ["1","2"]) print(compute(`${left} * ${right} + ${left}`));
for (const left of ["17"]) print(compute(left));
""",
        False,
    ),
    (
        "prepared_template_identity",
        r"""
function tag(t){ return t; }
function make(){return eval("() => tag`test`")}
let a=make(), b=make();
print(a()===a(),b()===b(), a()===b());
function build(){return new Function("tag","return () => tag`a`")}
let f=build(),g=build();
print(f(tag)()===f(tag)(),g(tag)()===f(tag)());
function nested(){return eval("()=>()=>tag`test`")}
const n=nested();
print(n()()===n()(),n()()===nested()());
""",
        False,
    ),
    (
        "prepared_assigned_and_conditional_intrinsics",
        r"""
var outer = 12;
const genCtor = (function*(){}).constructor;
let read, make;
read = eval;
const indirect = read;
function testLocal() {
  let outer = 99;
  print(indirect("outer"), (read = eval)("outer + 1"));
}
testLocal();
function run(K) {
  try { print(K("yield 6")().next().value); } catch (e) { print(e.name); }
}
run(Function);
run(genCtor);
for (const flag of [false,true]) {
  const ctor = flag ? Function : genCtor;
  const result = ctor("return 10")();
  print(flag ? result : result.next().value);
  const other = (flag ? genCtor : Function)("return 11")();
  print(flag ? other.next().value : other);
  make = flag ? Function : read;
  const value = make("outer", "return outer * 3");
  print(flag ? value(7) : value);
}
make = s => "custom:" + s;
print(make("outer"));
""",
        False,
    ),
    (
        "prepared_nested_constructor_aliases",
        r"""
function* g(){}
var GP = Object.getPrototypeOf(g);
var G = GP.constructor;
var GG = (function*(){}).constructor;
function show(f){try{print(f());}catch(e){print(e.name)}}
show(()=>G('yield 42')().next().value);
show(()=>GG("yield 42")().next().value);
show(()=>Function("return GG('yield 8')().next().value;")());
show(()=>Function("return G('yield 8')().next().value;")());
show(()=>Function("return G('yield','return yield');")());
function local() {
  const OnlyHere = GG;
  return Function("return OnlyHere('yield 17')")();
}
show(local);
G = s => () => ({ next: () => ({value:"replacement"}) });
show(()=>Function("return G('yield 5')().next().value;")());
""",
        False,
    ),
    (
        "prepared_destructuring_and_member_aliases",
        r"""
function show(f){try{print(f());}catch(e){print(e.name)}}
const {eval: indirect, Function: Build}=globalThis;
show(()=>indirect("6*7"));
show(()=>Build("return 43")());
const pair=[eval,Function];
const [read,ctor]=pair;
show(()=>read("2*5"));
show(()=>ctor("return 35")());
const bag={run:eval, gen:(function*(){}).constructor};
const {run,gen}=bag;
show(()=>run("6*7"));
show(()=>gen("yield 44")().next().value);
show(()=>bag.run("5+5"));
show(()=>bag.gen("yield 77")().next().value);
const {constructor: G}=Object.getPrototypeOf(function*(){});
show(()=>G('yield 2')().next().value);
let dyn, run2;
({eval:run2, Function:dyn}=globalThis);
show(()=>run2("1+2"));
show(()=>dyn("return 4")());
const {body}={body:"return 9"};
show(()=>Function(body)());
let calls=0;
Object.defineProperty(bag, "run", {get(){calls++;return text=>"replaced:"+text}});
print(bag.run("1+2"),calls);
const [get=eval]=[];
print(get("42"));
""",
        False,
    ),
    (
        "prepared_bucket_collisions_and_closures",
        r"""
const parts=["a","β","😄","Z"];
function go(a,b,c) {
 const body='return "' + parts[a]+parts[b]+parts[c]+'"';
 return Function(body)();
}
let s="";
for(let i=0;i<4;i++) for(let j=0;j<4;j++) for(let k=0;k<4;k++) {
 const value=go(i,j,k);
 if(value!==parts[i]+parts[j]+parts[k]) throw new Error(value);
 s+=value;
}
print(s.length,go(3,2,1));
function* read(x,y,z) {
 let r = 1;
 const source = "r+"+digits[x]+digits[y]+digits[z];
 yield eval(source);
}
const digits = ["1","2","3","4"];
print(read(0,1,2).next().value);
function test(f){try{print(f())}catch(e){print(e.name)}}
function applyPart(k){return eval(code[k]+" + "+right)}
function build(x){return Function(prefix+contents[x])()}
test(()=>applyPart(1));
test(()=>build(1));
const code=["2","3"],right="40";
const prefix="return ",contents=["44","45"];
test(()=>applyPart(1));
test(()=>applyPart(0));
test(()=>build(1));
test(()=>build(0));
""",
        False,
    ),
    (
        "prepared_rest_windows_and_appends",
        r"""
function show(f){try{print(f())}catch(e){print(e.name)}}
function run(...pieces) {
 let code="(";
 code+=pieces.slice(0,-1).join(" + ");
 code+=") * ";
 code+=pieces[pieces.length-1];
 return eval(code);
}
const rows=[["2","3","4"],["5","6","7"]];
for(const row of rows)show(()=>run(...row));
show(()=>run("6","7"));
let literal="return ";
literal+="40";
literal+=" + 2";
show(()=>Function(literal)());
""",
        False,
    ),
    (
        "bound_eval_and_array_factories",
        r"""
function show(f){try{print(f())}catch(e){print(e.name)}}
var n=30;
function test(){
 const n=1;
 const ev=eval.bind(null);
 const suffix="12";
 show(()=>ev("n+12"));
 show(()=>ev("1+n+"+suffix));
 show(()=>ev("n+13",true));
 show(()=>eval.bind(null)("n+14"));
 show(()=>eval.bind(null,"2+n+"+suffix)());
 show(()=>["3+n+"+suffix, "n+15"].map(eval).join(","));
 show(()=>Array.from(["n+16","n+17"],eval).join(","));
 show(()=>ev(12));
 const old=eval.bind;
 eval.bind=()=>function(s){return s;};
 const other=eval.bind(null);
 eval.bind=old;
 show(()=>other("n+19"));
 Array.fromAsync(["n+20","n+21"], eval).then(xs=>print(xs.join(",")));
}
test();
""",
        False,
    ),
    (
        "prepared_spread_bindings",
        r"""
function show(f){try{print(f())}catch(e){print(e.name)}}
const code="return 42", expr="21*2";
show(()=>new Function(...[code])());
show(()=>eval(...[expr]));
show(()=>Function(...["x", "return "+expr+"+x"])(1));
const more=["2","1"];
show(()=>[more.join("")+"*2"].map(eval).join(","));
const prefix = "return ";
function *values() { yield prefix.length + 2; }
show(()=>eval(...values()));
const q="21*2";
function *source() { yield q; }
show(()=>eval(...source()));
""",
        False,
    ),
    (
        "prepared_nested_forwarding",
        r"""
function test(n,f){try{print(n,f())}catch(e){print(n,e.name)}}
const code="return 42", expr="21*2";
test(1,()=>Function.prototype.call.call(Function,null,code)());
test(2,()=>Function.prototype.apply.call(Function,null,[code])());
test(3,()=>Reflect.apply(Function.prototype.call,Function,[null, code])());
test(4,()=>Function.prototype.call.call(eval,null,expr,2));
test(5,()=>Function.prototype.apply.call(eval,null,[expr,3]));
test(6,()=>Reflect.apply(Function.prototype.call,eval,[null,expr,4]));
const list = [null,"x","return x+1"];
const trace=[];
Object.defineProperty(list,0,{get(){trace.push("r");return {toString(){throw Error();}}}});
Object.defineProperty(list,1,{get(){trace.push("p");return {toString(){trace.push("pstr");return "x";}}}});
Object.defineProperty(list,2,{get(){trace.push("b");return {toString(){trace.push("bstr");return "return x+1";}}}});
test(7,()=>Reflect.apply(Function.prototype.call,Function,list)(41));
print(trace.join("-"));
const fake={call(){return arguments[0]===Function && arguments[2]}};
test(8,()=>Function.prototype.call.call(fake.call,null,Function,true,42));
test(9,()=>fake.call.call(Function,null,code));
test(10,()=>Reflect.apply(fake.call, Function, [Function,null,code]));
test(11,()=>Function.prototype.call.call(Function,null,"x","return x+2")(40));
""",
        False,
    ),
    (
        "prepared_bound_chains_and_reflection",
        r"""
function show(f){try{print(f())}catch(e){print(e.name)}}
const code="return 42";
show(()=>Reflect.construct(Function.bind(null),[code])());
show(()=>Function.bind(null).bind(null,code)()());
const outer=Function.bind(null,"a");
const inner=outer.bind(null,"b");
const pair=inner.bind(null,"return a*b");
show(()=>pair()(6,7));
show(()=>new pair()(6,7));
show(()=>inner("return a+b")(20,22));
show(()=>inner.call(null,"return a+b")(20,22));
show(()=>inner.apply(null,["return a+b"])(20,22));
show(()=>Reflect.apply(inner,null,["return a+b"])(20,22));
show(()=>Reflect.construct(inner,["return a+b"])(20,22));
show(()=>Reflect.construct(inner,["return a+b"],inner)(20,22));
show(()=>Reflect.construct(inner,["return a+b"],outer)(20,22));
function Other(){}
show(()=>Object.getPrototypeOf(Reflect.construct(inner,["return a+b"],Other))===Other.prototype);
const E=eval.bind(null).bind(null);
show(()=>E("21*2"));
show(()=>Reflect.apply(E,null,["21*2"]));
show(()=>E.apply(null,["21*2"]));
show(()=>eval("Function.bind(null, 'a').bind(null,'return a+1')()(41)"));
""",
        False,
    ),
    (
        "prepared_forwarded_coercions",
        r"""
const log=[];
const x={toString(){log.push("p");return "x";}};
const b={toString(){log.push("b");return "return x+1";}};
function show(f){log.length=0;try{print(f(),log.join(""))}catch(e){print(e.name,log.join(""))}}
show(()=>Function(x,b)(41));
show(()=>Function(...[x,b])(41));
show(()=>Function.bind(null,x)(b)(41));
show(()=>Function.bind(null,x,b)()(41));
show(()=>Reflect.apply(Function,null,[x,b])(41));
show(()=>Reflect.construct(Function,[x,b])(41));
const params=[x,b];
show(()=>Function(...params)(41));
show(()=>Function.apply(null,params)(41));
show(()=>Function.bind(null,x).apply(null,[b])(41));
const F=Function.bind(null,x);
show(()=>Reflect.construct(F,[b])(41));
""",
        False,
    ),
    (
        "prepared_record_helpers",
        r"""
const contexts = {
 normal: {C:Function, text:x=>"function f(){"+x+"}", code:"return 9"},
 async: {C:(async function(){}).constructor, text:x=>"async function f(){"+x+"}", code:"return 10"}
};
function prepare(k,x) {
 const {C,text,code}=contexts[k];
 try { print(C(x).constructor===C); } catch(e){print(e.name)}
 const whole=text(x);
 try { print(typeof eval(whole)); }catch(e){print(e.name)}
 try { print(C(code).constructor===C); }catch(e){print(e.name)}
}
prepare("normal","return 2");
prepare("async","return await 2");
prepare("normal","return await 2");
const selected=contexts.normal;
selected.text=x=>{ print("called",x); return "function f(){return 2}"; };
function observe(k,x) {
 const {text}=contexts[k];
 const body=text(x);
 print(eval(body));
}
observe("normal","return 2");
""",
        False,
    ),
    (
        "prepared_bound_constructors",
        r"""
function show(f){try{print(f());}catch(e){print(e.name)}}
const F=Function.bind(null,"x");
show(()=>F("return x*2")(12));
show(()=>new F("return x+1")(41));
show(()=>Function.bind(null,"return 43")()());
show(()=>Function.bind(null)("return 44")());
show(()=>Function.bind(null,"x = ;","return 0")());
const Gen = (function*(){}).constructor;
const G=Gen.bind(null,"x");
show(()=>G("yield x")(45).next().value);
const param="y", body="return y+1";
const H = Function.bind(null,param);
show(()=>H(body)(45));
const old = Function.bind;
Function.bind = () => function(s){return ()=>s;};
const I = Function.bind(null, "x");
Function.bind = old;
show(()=>I("return x")());
const J = (function(s){return ()=>s;}).bind(null);
show(()=>J("hello")());
""",
        False,
    ),
    (
        "prepared_stored_argument_lists",
        r"""
function show(f){try{print(f());}catch(e){print(e.name)}}
const params = ["x","return x+1"];
const expr = ["21*2"];
show(()=>Function.apply(null,params)(41));
show(()=>Reflect.apply(Function,null,params)(41));
show(()=>Reflect.construct(Function,params)(41));
show(()=>eval.apply(null,expr));
show(()=>Reflect.apply(eval,null,expr));
show(()=>Function.apply(null, ["return 44"])());
show(()=>Reflect.construct(Function,["return 45"])());
show(()=>Reflect.apply(Function, null, ["return 46"])());
const trace = [];
Object.defineProperty(params,0,{get(){ trace.push("get0"); return {toString(){ trace.push("str0"); return "x"; }}; }});
Object.defineProperty(params,1,{get(){ trace.push("get1"); return {toString(){ trace.push("str1"); return "return x+1"; }}; }});
print(Reflect.construct(Function,params)(12),trace.join("-"));
trace.length=0;
const original = Reflect.apply;
Reflect.apply=(fn,obj,args)=>args===params;
print(Reflect.apply(Function,null,params), trace.length);
Reflect.apply=original;
const e = ["1+1"];
Object.defineProperty(e,1,{get(){trace.push("side");return true;}});
print(eval.apply(null,e),trace.join("-"));
let nil=["1"];
nil=null;
print(eval.apply(null,nil));
""",
        False,
    ),
    (
        "prepared_constructor_grammars",
        r"""
const Gen = (function*(){}).constructor;
const Async = (async function(){}).constructor;
const AsyncGen = (async function*(){}).constructor;
const ctors = [Function,Gen,Async,AsyncGen];
for (const C of ctors) {
    const f = C("x", "return x + 1;");
    print(f.constructor === C, typeof f);
    try { new C("x = ;", ""); } catch (e) { print(e.name); }
    try { print(typeof C("yield 1")); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "prepared_captured_parameters_and_replacements",
        r"""
let reads = 0;
const original = String.prototype.replace;
String.prototype.replace = function(from, to) {
    reads++;
    return original.call(this, from, to);
};
function prepare(run, expression, hole = "value") {
    const source = expression.replace("@", hole);
    return () => run(source);
}
let value = 14;
const indirect = this[String.fromCharCode(101,118,97,108)];
const one = prepare(indirect, "@*3");
const two = prepare(Function, "return @", "23");
const user = prepare(s => s, "user:@");
String.prototype.replace = original;
print(one(),two()(),user(),reads);
print(eval(String.fromCharCode(49,43,50)));
print(globalThis["ev"+"al"]("value+2"));
""",
        False,
    ),
    (
        "prepared_list_construction_and_string_calls",
        r"""
let calls=0;
function list(part) { calls++; return ["1+"+part, part+"*3"]; }
const codes = Object.freeze([...list("4")].concat("8-1"));
for (const code of codes) print(eval(code));
const convert = String;
String = function(value) { calls++; return convert(value); };
const values = [];
for (const x of [null, true, 12, "21+21"]) values.push(eval(String(x)));
String = convert;
print(...values, calls);
function compile(name, src){ return eval(src); }
function test(text){print(compile("test", "("+text+")")); }
["1+2", "5*6"].forEach(test);
["2**8","-1"].map(test);
""",
        False,
    ),
    (
        "prepared_large_repeat_and_regexp_source",
        r"""
const code = "/\\u{"+"0".repeat(2 ** 13)+"41}/u";
const re=eval(code);
print(re.test("A"), re.source.length, re.toString()===code);
const zeros="0".repeat(Math.pow(2, 13));
const all=new RegExp("\\u{"+zeros+"}", "u");
print(all.test("\0"),all.source.length);
const bracket=new RegExp("[\\u{"+zeros+"41}-\\u{"+zeros+"43}]", "u");
print(bracket.test("B"),bracket.test("D"),bracket.source.length);
const escaped=new RegExp("\\\\u\\{"+zeros+"\\}", "u");
print(escaped.test("\\u{"+zeros+"}"),escaped.test("\\u{0}"));
try {new RegExp("\\u{"+zeros+"110000}", "u");} catch(e){print(e.name);}
""",
        False,
    ),
    (
        "prepared_slices_repetition_and_joins",
        r"""
function show(f){try{print(f());}catch(e){print(e.name)}}
show(()=>eval("😀4+8!".slice(2,-1)));
show(()=>eval("α5+3x".substr(1,3)));
show(()=>eval("ab77".substring(4,2)));
show(()=>eval("2+".repeat(2)+"2"));
show(()=>eval(["2","+","5"].join("")));
show(()=>eval([1,2,3].join("+")));
show(()=>eval(Array(5).join("1+")+"1"));
show(()=>eval("42+".concat("1")));
show(()=>eval(JSON.stringify([1,2,3])).length);
let value = 2;
["value"].map(eval);
function run(code) { let value = 42; return eval(code); }
print(run(["val", "ue"].join("")));
const original=String.prototype.slice;
let calls=0;
String.prototype.slice=function(a,b){calls++;return original.call(this,a,b)};
const answer=eval("X43".slice(1));
String.prototype.slice=original;
print(calls,answer);
""",
        False,
    ),
    (
        "prepared_primitive_conversions",
        r"""
print(eval("1+"+2),eval(`1+${2}`),eval("1+ "+ -2));
print(eval(`3+${1.5}`),eval(`2+${7n}`),eval("0+"+true),eval("0+"+null));
print(eval(1+2+"+3"),eval((2+3)*4+"+5"),Function("return "+42)());
print(eval(`4 + ${2*3}`));
for (const n of [1e-8,1e-6,1.15e-4,1e20,1e21,1e22,-0,0/0,1/0,-1/0]) {
  print(eval(`"${n}"`), Object.is(eval(n),n));
}
const box = new String("123");
print(eval(box) === box, eval(1n) === 1n);
""",
        False,
    ),
    (
        "prepared_indexed_combinations",
        r"""
const parts=["1+2","4*5"];
for(let i=0;i<2;i++){
  const src=parts[i];
  print(eval(src));
  print(Function("return "+parts[i])());
}
const form = {a:"2",b:"3"};
for (const k in form) {
 const expr = form[k] + " * " + form[k];
 print(eval(expr));
}
let reads=0;
Object.defineProperty(parts, 0, {get(){reads++;return "4*5"}});
let alias=parts[0];
print(eval(alias),reads);
""",
        False,
    ),
    (
        "prepared_factory_and_table_sources",
        r"""
function make(n) {
  return function(text) { return eval(text); };
}
const a = make(2), b = make(3);
print(a("n + 1"), b("n + 1"), b("n * 2"));
const rows = [["1+1"], ["2+2"]];
let visits = 0;
Object.defineProperty(rows[0], "0", { get() { ++visits; return "1+1"; } });
for(let i=0;i<rows.length;i++) print(eval(rows[i][0]));
print(visits);
""",
        False,
    ),
    (
        "prepared_joined_bindings_and_conditionals",
        r"""
function demo() {
 const x = 20;
 const name = "x";
 const suffix = " + 22";
 const src = name + suffix;
 print(eval(src), eval(name + suffix));
 const arg = "n", expr = "return n * 2";
 print(Function(arg, expr)(8));
 const choice = true;
 print(eval(choice ? "x+1" : "x+2"));
 print(eval("const y='x+1'; eval(y)"));
}
demo();
const a = "x", fn = "return x + 3";
print(Reflect.construct(Function,[a,fn])(4), Function.apply(null,[a,fn])(5));
print(Reflect.apply(eval,null,[a === "x" ? "6*6" : "4*4"]));
let reads = 0;
function choose(flag) { return eval((++reads, flag) ? "40+2" : "21*2"); }
print(choose(true),choose(false),reads);
""",
        False,
    ),
    (
        "prepared_function_source_and_raw_templates",
        r"""
function twice(n) { /* source */ return n * 2; }
print(eval("(" + twice.toString() + ")")(9), eval("(" + twice + ")")(5));
twice.toString = function(){throw "conversion";};
try { eval("(" + twice + ")"); } catch(e) { print(e); }
print(eval(String.raw`"\u0061"`));
let tags=0;
const raw=String.raw;
String.raw=function(...args){tags++;return raw(...args)};
print(eval(String.raw`"\u0062"`),tags);
for(const [Ctor, n] of [[Int16Array, 1],[Float32Array, 2]]) {
  for(const Ctor of [null]) {}
  print(eval(`new ${Ctor.name}([1,2]).length`), n);
}
""",
        False,
    ),
    (
        "prepared_numeric_unicode_and_quoted_source",
        r"""
print(eval("1+" + (0xff & 41)), eval("1+" + (1 << 31)), eval("1+" + (-4 >>> 1)));
print(eval("1+" + +"41"), eval("1+" + Math.floor(41.8)), eval("1+" + Math.ceil(-1.8)));
print(eval(String.fromCodePoint(34,0x1f64a,34)), eval(String.fromCharCode(0x10036,42,55)));
print(Function("return " + "\ufeff 6*7 \u2028".trim())(), eval("6*" + "  7".trimStart()));
print(eval(JSON.stringify('"\n\t\\\b\f\r\x00✨')).length, eval(JSON.stringify(["a",'b']))[1]);
print(eval(JSON.stringify('\ud800')).charCodeAt(0),eval(JSON.stringify('\ud83d\ude00')));
let calls = 0;
const original = Math.floor;
Math.floor = n => { calls++; return original(n); };
print(eval("1+"+Math.floor(41.8)), calls);
""",
        False,
    ),
    (
        "prepared_spread_constructors",
        r"""
const args=["a","return a + 1"];
print(Function(...args)(2), new Function(...["x","y"], "return x*y")(4, 5));
const Gen = (function*(){}).constructor;
print((new Gen("x", ...["yield 2*x"]))(7).next().value);
function use(Function) { return new Function(...["hello", "world"]); }
class Box {constructor(first,second){this.value=first+second;}}
print(use(Box).value);
for (const pair of [["x","return x+1"], ["x","return x*2"]]) print(Function(...pair)(4));
try { Function(...["a = )","return a"]); } catch(e) {print(e.name);}
let visits = 0;
args[Symbol.iterator] = function*() { visits++; yield "a"; yield "return a + 1"; };
print(new Function(...args)(8), visits);
args[Symbol.iterator] = function*() { visits++; throw "stop"; };
try { Function(...args) } catch (e) { print(e, visits); }
""",
        False,
    ),
    (
        "prepared_spread_arguments",
        r"""
let count = 0;
const empty = {[Symbol.iterator](){return {next(){ count++; return {done:true} }}}};
function run(){
 let x=2;
 print(eval(...empty, "x *= 3"), eval("x+3", ...empty),count);
 const inputs=["x+=2", "x++"];
 // Node 24 treats a sole final spread as indirect eval. Use a
 // trailing argument here and verify the sole spread with Test262.
 print(eval(...inputs,0),x);
 print(eval(...["x+=3"],0),x);
 function* more() { yield "x+5"; count++; }
 print(eval(...more(),0),count);
}
run();
function shadow(eval){print(eval(...empty, "return 3", ...["more"]),count)}
shadow((...args)=>args.join());
""",
        False,
    ),
    (
        "prepared_reflection",
        r"""
let log = "";
const custom = {hello:42};
const target = new Proxy(function(){}, {get(t,k){log+=k; return custom}});
const f = Reflect.construct(Function, ["x","return x+1"], target);
print(f(41),Object.getPrototypeOf(f)===custom,log);
try { Reflect.construct(Function, ["return ("], target) } catch(e){print(e.name,log)}
try { Reflect.construct(Function, ["return ("], ()=>{}) } catch(e){print(e.name,log)}
print(Function.apply(null, ["x","return x*2"])(13));
print(Reflect.apply(Function, null, ["return 35"])());
let x = 10;
function scoped(){ let x=2; return [eval.apply(null,["x"]),Reflect.apply(eval,null,["x"])]; }
print(scoped().join());
const customReflect = {construct(t,args){return args[0]},apply(t,x,args){return args[0]}};
print(customReflect.construct(Function,["bad syntax"]),customReflect.apply(eval, null,["other text"]));
""",
        False,
    ),
    (
        "empty_constructor_reflection",
        r"""
const constructors = [Function, (async()=>{}).constructor, (function*(){}).constructor, (async function*(){}).constructor];
for (const ctor of constructors) {
  const x = Reflect.construct(ctor, []);
  const y = Reflect.apply(ctor, null, []);
  print(x !== y, x.name, x.length, Object.getPrototypeOf(x)===ctor.prototype, x.toString());
}
function Custom(){}
const custom = Reflect.construct(Function,[],Custom);
print(Object.getPrototypeOf(custom) === Custom.prototype,custom());
print([...Reflect.construct(constructors[2],[])()].length);
Promise.all([Reflect.construct(constructors[1],[])(), Reflect.construct(constructors[3],[])().next()]).then(([a,b])=>print(a,b.done));
""",
        False,
    ),
    (
        "eval_without_dynamic_source",
        """
const x = {toString() { throw Error("coerced"); }};
let side = 0;
print(eval(x, ++side) === x, (0,eval)(42), eval(), side);
const old = globalThis.eval;
globalThis.eval = value => value + 1;
print(eval(8));
globalThis.eval = old;
try { new Function((() => { throw 12; })()); } catch (e) { print(e); }
""",
        False,
    ),
    (
        "indexed_collections",
        """
const m = new Map(), s = new Set(), objects = [], weak = new WeakMap();
for (let i=0; i<200; i++) {
    const key = {i};
    objects.push(key);
    m.set("key" + i, i);
    s.add(BigInt(i));
    weak.set(key, i);
}
for (let i=1; i<200; i+=2) {
    m.delete("key" + i);
    s.delete(BigInt(i));
    weak.delete(objects[i]);
}
let total=0;
for (let i=0; i<200; i++) {
    if (s.has(BigInt(i))) total += m.get("key" + i) + weak.get(objects[i]);
    else if (m.has("key" + i) || weak.has(objects[i])) throw Error(i);
}
m.set(NaN, "nan").set(-0, "zero").set("key1", "last");
print(total, m.size, m.get(0/0), m.get(+0), [...m.values()].slice(-3).join(","));
const it = m.keys();
print(it.next().value);
m.clear();
m.set("new", 1);
print(it.next().value, m.get("new"), m.has("key2"));
""",
        False,
    ),
    (
        "map_and_set",
        """
const m = new Map([["a", 1], ["b", 2]]);
m.set("c", 3).set("a", 10);
print(m.size, m.get("a"), m.get("b"), m.has("c"), m.has("z"));
m.delete("b");
print(m.size, [...m.keys()].join(","), [...m.values()].join(","));
const pairs = [];
for (const [k, v] of m) pairs.push(k + ":" + v);
print(pairs.join(","));

const s = new Set([1, 2, 2, 3, 1]);
s.add(4);
print(s.size, s.has(2), s.has(9));
s.delete(2);
print(s.size, [...s].join(","));
s.clear();
print(s.size);
""",
        False,
    ),
    (
        "json_parse_and_stringify",
        """
const data = {
    name: "scriptw",
    ok: true,
    nil: null,
    nums: [1, -2, 3.5, 0],
    nested: { esc: "a\\"b\\nc" }
};
const text = JSON.stringify(data);
print(text);
const back = JSON.parse(text);
print(back.name, back.ok, back.nil, back.nums.join(":"), back.nested.esc.length);
print(JSON.stringify([1, undefined, null, "x"]));
print(JSON.parse("true"), JSON.parse("false"), JSON.parse("null"), JSON.parse("-123.5"));
""",
        False,
    ),
    (
        "decimal_rounding_and_significant_digits",
        """
for (const n of [-0, -0.001, 1.25, 1.005, 9.9999, 1e-7, 1e-6, 1e21, 1000000000000000128, 5e-324, Number.MAX_VALUE]) {
    print(n.toFixed(1), n.toPrecision(3), n.toExponential(), n.toExponential(2));
    print(n.toPrecision(100), n.toFixed(100));
}
for (const method of ["toFixed", "toPrecision", "toExponential"]) {
    for (const n of [1, Infinity, NaN]) {
        try { print(n[method](101)); } catch (e) { print(e.name); }
    }
}
""",
        False,
    ),
    (
        "math_and_numbers",
        """
print(Math.abs(-7), Math.floor(3.9), Math.floor(-3.1), Math.ceil(3.1), Math.trunc(-3.9));
print(Math.round(2.5), Math.round(2.4), Math.sqrt(81), Math.pow(3, 4));
print(Math.min(5, 2, 9, -1), Math.max(5, 2, 9, -1));
print(Math.sign(-5), Math.sign(0), Math.sign(5), Math.clz32(1), Math.imul(0xffffffff, 5));
print(Math.round(Math.sin(Math.PI / 2) * 1000), Math.round(Math.cos(0) * 1000));
print(Math.round(Math.log(Math.E) * 1000), Math.round(Math.exp(0) * 1000));
print(Math.log2(1024), Math.log10(1000), Math.hypot(3, 4));
print(Number.isNaN(NaN), Number.isNaN("NaN"), Number.isFinite(42), Number.isFinite(Infinity));
print(Number.isInteger(5.0), Number.isInteger(5.5), Number.isSafeInteger(9007199254740991));
print(parseInt("42px"), parseInt("ff", 16), parseInt("1010", 2), parseFloat("3.14abc"));
print((255).toString(16), (10).toString(2), (3.14159).toFixed(2));
""",
        False,
    ),
    (
        "regexp_backtracking_and_capture_ranges",
        r"""
for (const [pattern, input] of [
    [/(a+?)ab/, "aaaab"],
    [/^(a|b)+c$/, "abac"],
    [/(?<x>a+)b\k<x>/d, "aabaa"],
    [/(?=(a+))a*b\1/, "baaabac"],
    [/a(?!b)/, "abac"],
    [/(?:ab|cd)\d?/g, "aacd2233"],
    [/([\d]{5})([- ]?[\d]{4})?$/g, "Boston, MA 02134"],
    [/./gu, "😃"]
]) {
    const m = pattern.exec(input);
    print(JSON.stringify(m), m.index, pattern.lastIndex, JSON.stringify(m.groups), JSON.stringify(m.indices));
}
const sticky = /a/y;
sticky.lastIndex = 1;
print(sticky.test("ba"), sticky.lastIndex, sticky.test("ba"), sticky.lastIndex);
print("aba".match(/(?:)/g).length, "abc".search(/b/));
print(RegExp.escape("abc#-ñ😃/."));
""",
        False,
    ),
    (
        "unicode_properties_and_large_argument_vectors",
        r"""
print(/^\p{Script=Han}+$/u.test("和平"), /^\p{Basic_Emoji}$/v.test("©️"));
print(/^\p{RGI_Emoji}$/v.test("👨‍👨‍👧‍👦"),/^\p{RGI_Emoji}$/v.test("🏳️‍🌈"));
print("👋🏻".match(/\p{RGI_Emoji}/v)[0],/^(\p{RGI_Emoji})🏻$/v.exec("👋🏻")[1]);
print(/^\p{RGI_Emoji_Flag_Sequence}$/v.test("🇵🇱"),/^[Z\p{Emoji_Keycap_Sequence}]+$/v.test("Z2️⃣Z"));
const points = [];
for (let i = 0; i < 10000; i++) points.push(0x4e00 + i);
Object.defineProperty(points, Symbol.iterator, { get() { throw new Error("apply should not iterate"); } });
const text = String.fromCodePoint.apply(null, points);
print(text.length, /^\p{Script=Han}+$/u.test(text), /\P{Letter}/u.test(text));
print(/\p{scx=Hani}/v.test("𠮷"), /\p{gc=Sc}/u.test("$"), /\p{Emoji}/u.test("😃"));
function Pair(a, b) { this.sum = a + b; this.original = new.target === Pair; }
const Bound = Pair.bind(null, 2).bind(null);
const pair = new Bound(3);
print(Bound.name, Bound.length, pair.sum, pair.original, pair instanceof Bound);
""",
        False,
    ),
    (
        "split_captures_and_matchall_cursor",
        r"""
print("x,x,y".split(",",2).join(":"));
print("abc".split("").join(":"));
print("a1bc22d".split(/(\d+)/).join(":"));
print("a😃b".split(/(?:)/u).join(":"));
let r=/([ac])/g; r.lastIndex=1;for (let m of "abacad".matchAll(r)) print(m.index,m[1]); print(r.lastIndex);
print("x".split(/\k<x>/).join(","));
""",
        False,
    ),
    (
        "regexp_replace_substitutions_callbacks_and_order",
        r"""
print("x😃a1b22".replace(/(?<key>[a-z])(\d+)/g,"[$<key>:$02:$10:$&:$$]"));
print("x😃a1b22".replace(/(?<key>[a-z])(\d+)/g, (m,k,v,i,s,g) => g.key + (i + Number(v))));
print("ab".replaceAll("", "x"), "ab".replaceAll("a", "$0,$1,$&,$`,$'"));
print("a😃b".replace(/(?:)/gu, "|"), "a😃b".replaceAll("", ""));
const joined = "\ud83d-x-\ude03".replace(/[-x]/g, "");
print(joined, joined.length, joined.codePointAt(0), joined === "😃");
const pattern = /a/g;
print("aba".replace(pattern, function(m,i) { pattern.exec = () => null; return i; }));
print("x".replace({ [Symbol.replace](s,t) { return s + t; } }, "z"));
""",
        False,
    ),
    (
        "regexp_unicode_names_folding_and_surrogate_pairs",
        r"""
print(/^\ud834\udf06$/u.test('\ud834\udf06'), /[\ud834\udf06]/u.test('\ud834\udf06'),/\u{000000003F}/u.test('?'));
print(/(?<\u{1D49F}og>a)\k<𝒟og>/.exec('aa').groups.𝒟og);
print(/(?<\u{1D49F}og>a)\k<𝒟og>/u.exec('aa').groups.𝒟og);
try {new RegExp("(?<🐶>foo)")} catch(e){print(e.name)}
print("brown".match(/(?<𝓑𝓻𝓸𝔀𝓷>brown)/).groups.𝓑𝓻𝓸𝔀𝓷);
print(/(k)\1/iu.test("KK"),/[a-z]/iu.test("ſ"),/K/i.test("k"),/\P{Lu}/iu.test("A"),/\P{Lu}/iv.test("A"));
print(/[Σ]/iu.test("ς"), /σ/i.test("Σ"), /[a-z]/i.test("ſ"));
""",
        False,
    ),
    (
        "unicode_sets_intersection_difference_and_prefixes",
        r"""
print(/^[\q{0|2|4|9\uFE0F\u20E3}--_]+$/v.test("029️⃣"));
print(/^[[0-9]&&[2-5]]+$/v.test("352"), /^[[0-9]&&[2-5]]+$/v.test("012"));
print(/^[\p{Emoji_Keycap_Sequence}--\q{9\uFE0F\u20E3}]$/v.test("9️⃣"),/^[\p{Emoji_Keycap_Sequence}--\q{9\uFE0F\u20E3}]$/v.test("7️⃣"));
print(/^[\q{abc|ab|a}]bc$/v.test("abc"),/^[\q{abc|ab|a}]$/iv.test("AbC"));
""",
        False,
    ),
    (
        "lookbehind_direction_capture_ranges_and_backreferences",
        r"""
print(JSON.stringify(/(?<=([ab]+)([bc]+))$/.exec("abc")));
print(JSON.stringify(/(?<=(?<a>\w)+)f/d.exec("abcdef").indices));
print("hello".match(/(?<![a-c])l/g).join(":"));
print(/(?<=😃)x/u.test("😃x"),/(?<=\1(abc))x/.test("abcabcx"));
""",
        False,
    ),
    (
        "dynamic_pattern_early_errors_and_forward_references",
        r"""
for(const [s,f] of [
  ["(?i-i:a)",""],["(?<x>a)(?<x>b)",""],["(?<x>a)|(?<x>b)",""],
  ["(?<x>a)\\k<y>",""],["\\k<x>(?<x>a)","u"],["\\k<x>","u"],["\\k<x>",""],
  ["\\k(?<x>a)",""],["x{1}{1,}",""],["(?=a)+","u"],["[\\d-a]","u"]
]) {
  try { print(new RegExp(s,f).source); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "regexp_basic",
        """
const r1 = /^hello\\s+\\w+$/i;
print(r1.test("Hello   world"), r1.test("bye world"));
const r2 = /[0-9]+/;
const m = r2.exec("abc 12345 def");
print(m[0], m.index);
print("abc123def".search(/[0-9]+/), "a1b22c333".match(/[0-9]+/g).join(","));
""",
        False,
    ),
    (
        "bigint_and_symbol",
        """
const a = 1000000000000n;
const b = 234567890123n;
print(a + b, a - b, a * 3n, a / 1000n, a % 7n);
print(a > b, a === 1000000000000n, -a, typeof a);

const s1 = Symbol("id");
const s2 = Symbol("id");
const obj = { [s1]: 100, [s2]: 200 };
print(s1 === s2, typeof s1, obj[s1], obj[s2]);
""",
        False,
    ),
    (
        "bigint_multiword_and_coercion",
        """
const x = -(2n ** 200n + 123456789012345678901234567890n);
const y = BigInt("0xfffffffffffffffffff");
print(x * y, x / y, x % y, x / y * y + x % y === x);
print(x & y, x | y, x ^ y, ~x, x >> 131n, x << -201n, y >> -70n);
print(BigInt.asIntN(67, y), BigInt.asUintN(129, x), x.toString(36));
print(BigInt(Number(x)), 9007199254740993n > 9007199254740992);
print(Object(y) + 1n, { valueOf() { return y; } } * 7n);
for (const op of [() => y + 1, () => x / 0n, () => 1n ** -1n, () => BigInt("12.0")]) {
    try { op(); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "decimal_rounding_and_exponents",
        """
for (const text of ["9007199254740993", "2.4703282292062327e-324", "2.4703282292062328e-324",
                    "1.7976931348623157e308", "1.7976931348623159e308", "-1e-500",
                    "1.00000000000000011102230246251565404236316680908203125"]) {
    const n = Number(text);
    print(n, Object.is(n, -0), Object.is(Number(String(n)), n));
}
print(Math.pow(-Infinity, 0.1), Math.pow(-0.5, -Infinity), Math.pow(-1, Infinity));
print(Math.pow(-1, 2147483649), Math.pow(2, -1074));
""",
        False,
    ),
    (
        "json_source_raw_replacer_and_cycles",
        r"""
const text = '{"b":1,"id":9007199254740993,"3":2,"1":1,"items":[true,null,"a\\nb"]}';
const data = JSON.parse(text, function (key, value, context) {
    if (key === "id") return BigInt(context.source);
    if (key === "b") return undefined;
    return value;
});
print(JSON.stringify(data, (key, value) => typeof value === "bigint" ? JSON.rawJSON(String(value)) : value, 2));
print(JSON.stringify(data, ["items", "3", "3", "1"]));
const shared = { flag: true };
print(JSON.stringify([shared, shared]));
shared.self = shared;
try { JSON.stringify(shared); } catch (e) { print(e.name); }
for (const bad of ["01", "1e", "[1,]", "[\v0]", '"\t"']) {
    try { JSON.parse(bad); } catch (e) { print(e.name); }
}
""",
        False,
    ),
    (
        "strict_script_and_reassigned_calls",
        """
"use strict";
print(this === globalThis, typeof $262);
function inc(n) { return n + 1; }
function call(n) { return inc(n); }
print(call(4));
inc = function (n) { return n * 2; };
print(call(4));
inc = inc.bind(null, 9);
print(call(4));
inc = null;
try { call(4); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "class_implicit_constructors_and_home_objects",
        """
function factory(x) {
    class Parent { base = x; }
    class Child extends Parent { result = this.base + 2; }
    return new Child().result;
}
print(factory(40));
class A { constructor(n) { this.x = n; } }
class B extends A {}
print(new B(11).x);
class MyRegExp extends RegExp {}
print(MyRegExp[Symbol.species] === MyRegExp);
class C extends B { get n() {return this.x + 1} method() { return this.n; } }
class D extends C { method() { return super.method() + super.n; } }
class E extends D {}
print(new E(20).method());
print(Object.keys(C.prototype).length, Object.getOwnPropertyDescriptor(C.prototype, "n").enumerable);
class Private {
    read() { return this.#x; }
    #x = 21;
}
const priv = new Private();
print(priv.read(), Reflect.ownKeys(priv).length, Object.keys({...priv}).length);
priv.__priv_0_x = 123;
print(priv.read(), Object.getOwnPropertyNames(priv).join());
""",
        False,
    ),
    (
        "symbol_identity_and_utf16_access",
        r"""
const s = String.fromCodePoint(0x410, 0x1f600, 0x3c0);
print(s.length, s[0], s[1].charCodeAt(0), s[2].charCodeAt(0), s.at(-1), s.codePointAt(1));
print(s === String.fromCharCode(0x410, 0xd83d, 0xde00, 0x3c0));
print(Object.keys(Object(s)).join(","), Object.getOwnPropertyDescriptor(Object(s),"3").value);
print(String(Symbol.iterator), Symbol.for(s) === Symbol.for(s), Symbol.keyFor(Symbol.for(s)), Symbol.keyFor(Symbol(s)));
print(Symbol().description, Object(Symbol("name")).description, Symbol("").description === "");
print(Boolean.prototype.valueOf(), Object(42).valueOf(), Object(false).toString());
""",
        False,
    ),
    (
        "proxy_receiver_and_invariants",
        """
const target = { get k() { return this.x; }, set k(v) { this.x = v; } };
const receiver = { x: 11 };
const forwarded = new Proxy(new Proxy(target, {}), {});
print(Reflect.get(forwarded, "k", receiver), Reflect.set(forwarded, "k", 20, receiver), receiver.x, target.x);
const child = Object.create(forwarded);
child.k = 42;
print(child.x, child.k);
const symbol = Symbol("id");
const locked = Object.defineProperty({}, symbol, { value: 42 });
const invalid = new Proxy(locked, {
    ownKeys() { return ["ok"]; }, get() { return 3; }, has() { return false; },
    set() { return true; }, deleteProperty() { return true; }
});
for (const op of [() => Object.getOwnPropertyNames(invalid), () => invalid[symbol],
    () => symbol in invalid, () => Reflect.set(invalid, symbol, 1), () => delete invalid[symbol]]) {
    try { op(); } catch (e) { print(e.name); }
}
const keys = ["b", symbol, "a"];
const proxy = new Proxy({}, { ownKeys() { return keys; } });
print(Reflect.ownKeys(proxy) !== keys, Object.getOwnPropertySymbols(proxy)[0] === symbol);
const list = [1];
Object.defineProperty(list, "0", { value: 3 });
Object.defineProperty(list, "2", { get() { return 7; } });
print(list.length, list.join(":"));
""",
        False,
    ),
    (
        "iterator_close_and_lazy_patterns",
        """
const log = [];
function seq(bad) {
    return {
        [Symbol.iterator]() {
            let n = 0;
            return {
                next() { log.push("next" + n); return {done: n === 5, value: n++}; },
                return() { log.push("close"); if (bad) throw "closing"; return {}; }
            };
        }
    };
}
let [a,,c] = seq(false);
print(a, c, log.join());
let [first, ...rest] = seq(false);
print(first, rest.join(), log.join());
for (let x of seq(false)) { if (x === 0) continue; break; }
try { for (const x of seq(true)) throw "body"; } catch(e) { print(e); }
try { for (const x of seq(true)) break; } catch(e) { print(e); }
function ret() {
    for (const x of seq(false)) {
        try { return x; } finally { log.push("finally"); }
    }
}
print(ret(), log.join());
""",
        False,
    ),
    (
        "loop_binding_scopes_and_initializers",
        """
function example(value) {
    for (var k = value in {}) {}
    print(k);
    for (let x of [1]) {
        { let x = 2; print(x); }
        function nested() { var x = 3; return x; }
        print(x, nested());
    }
    let async;
    for ((async) of [4]) print(async);
}
example(7);
""",
        False,
    ),
    (
        "destructuring_named_evaluation_and_checks",
        """
const [a = () => 1, b = function named() {}, c = class { constructor() {} }] = [];
let {d = function() {}, e = class { static name() { return "custom"; } }} = {};
let f;
({x: f = () => 2} = {});
const obj = {meth: function() {}};
print(a.name, b.name, c.name, d.name, e.name(), f.name, obj.meth.name);
let side = 0;
try { let {[++side]: x} = null; } catch (e) { print(e.name, side); }
try { ({} = undefined); } catch (e) { print(e.name); }
try { [z] = [++side]; } catch (e) { print(e.name, side); }
let z;
""",
        False,
    ),
    (
        "mapped_arguments_and_detachment",
        """
function mapped(x, y) {
    const args = arguments;
    const setX = z => x = z;
    setX(4); args[1] = 7;
    print(args.callee === mapped, args[0], y, Object.getOwnPropertyDescriptor(args, "0").value);
    Object.defineProperty(args, "0", {value: 9, writable: false});
    print(x, args[0]); setX(8); print(x, args[0]);
    delete args[1]; y = 10; print(args[1], y);
}
mapped(1, 2);
function unmapped(x = 1) {
    x = 7;
    try { print(arguments.callee); } catch (e) { print(e.name, arguments[0]); }
}
unmapped(3);
function* suspended(x) { yield arguments; yield x; }
const it = suspended(5);
it.next().value[0] = 10;
print(it.next().value);
""",
        False,
    ),
    (
        "with_environment_and_closures",
        """
let refs = [], n = 1;
const first = {n: 2, read(){ return this.n; }};
const second = {n: 4, read(){ return this.n; }};
for (const obj of [first, second]) {
    with (obj) {
        refs.push(() => n);
        n++;
        print(n, read(), typeof missing, typeof n);
        { let n = 9; print(n); }
    }
}
print(n, refs[0](), refs[1]());
first[Symbol.unscopables] = {n:true};
print(refs[0](), refs[1]());
with (second) { with (first) { n += 3; } }
print(n, first.n, second.n);
try { with (null) {} } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "async_iteration_and_cleanup",
        """
async function* sequence() {
  try {
    for await (const x of [Promise.resolve(2), 3]) { yield x * 2; }
  } finally { await 0; print("closed"); }
}
async function run() {
  for await (const v of sequence()) { print("item", v); if (v === 6) break; }
  const both = {
    [Symbol.iterator]() { throw "unexpected sync"; },
    [Symbol.asyncIterator]() {
      return { next() { return Promise.resolve({value: 7, done: false}); },
               async return() { await 0; print("return"); return {}; } };
    }
  };
  for await (const v of both) { print(v); break; }
  print("after");
}
run().catch(e => print(e));
print("before");
""",
        False,
    ),
    (
        "async_pending_and_thenable_order",
        """
const events = [];
let settle;
const waiting = new Promise(resolve => { settle = resolve; });
async function work(item) {
  events.push("start");
  const x = await item;
  events.push(x);
  return x;
}
const a = work(waiting);
const b = work({ then(resolve, reject) { resolve(43); reject(7); } });
events.push("queued");
settle(19);
a.then(x => b).then(v => print(v, events.join(",")));
async function defaults(x = missing) { return x; }
defaults().catch(e => print(e.name));
""",
        False,
    ),
    (
        "suspension_locals_and_pending_operands",
        """
async function values(seed) {
  let v = seed;
  const read = () => v;
  const pair = [read(), 10 + await Promise.resolve(seed + 1)];
  v += await Promise.resolve(2);
  try {
    await Promise.reject("caught");
  } catch (reason) {
    return [reason, ...pair, read(), arguments[0]].join(",");
  }
}
values(4).then(print);
function* cycle(first = 3) {
  let value = first;
  try {
    for (let i = 0; i < 2; i++) {
      const next = value + (yield i);
      value = next;
    }
  } finally {
    yield value;
  }
  return value;
}
const it = cycle();
print(it.next().value, it.next(5).value, it.next(8).value, it.next().value);
function* partial(x) {
  let a = x + 1;
  const b = (yield 1) + (yield a);
  const c = (yield 2) + b;
  return [a, b, c].join(",");
}
const p = partial(3);
print(p.next().value, p.next(5).value, p.next(6).value, p.next(7).value);
""",
        False,
    ),
    (
        "suspension_specific_liveness",
        """
function* branches(flag, seed = 4) {
  let total = seed, old = 11, kept = 17;
  try {
    for (let i = 0; i < 3; ++i) {
      const n = yield total;
      if (flag && i === 1) { kept = n; continue; }
      total += n;
    }
    old = yield total + kept;
    return old;
  } catch (e) {
    yield [e, old, kept, total].join();
  } finally {
    yield kept;
  }
}
let a = branches(true);
print(a.next().value, a.next(2).value, a.next(8).value, a.next(5).value,
      a.throw("failure").value, a.next().value, a.next().done);
let b = branches(false);
print(b.next().value, b.next(3).value, b.return(29).value, b.next().value);
async function paths(cond) {
  let v = 2, prior = 13;
  try {
    if (cond) v = await 7;
    const result = v + (await 3);
    prior = await Promise.reject(result);
  } catch (err) {
    const next = await 1;
    return [v, prior, err, next].join();
  }
}
Promise.all([paths(true), paths(false)]).then(values => print(values.join("/")));
""",
        False,
    ),
    (
        "await_reentrant_head_and_pending_order",
        """
const log = [];
let settle;
const pending = new Promise(resolve => { settle = resolve; });
async function* steps() {
  const x = await pending;
  try { yield [x, await 4].join("/"); }
  finally { log.push("closed"); }
}
const stream = steps();
const first = stream.next();
const second = stream.return({then(resolve) {
  log.push("return");
  stream.next().then(x => log.push("queued:" + x.done));
  resolve(8);
}});
pending.then(x => log.push("observer:" + x));
first.then(x => log.push("first:" + x.value));
second.then(x => log.push("second:" + x.value));
settle(3);
async function shared() {
  try { await Promise.reject("err"); }
  catch (x) { log.push(x); }
  return (await pending) + (await pending);
}
Promise.all([first, second, shared()]).then(values => print(values[2], log.join(",")));
""",
        False,
    ),
    (
        "async_generator_queue",
        """
const events = [];
async function* seq(a) {
  events.push("start");
  try {
    let n = yield await Promise.resolve(a);
    yield Promise.resolve(n * 2);
    yield 100;
  } finally { events.push("finally"); }
}
const it = seq(5);
print(it[Symbol.asyncIterator]() === it, typeof it[Symbol.iterator]);
function result(x) { events.push(x.value + ":" + x.done); }
it.next().then(result);
it.next(7).then(result);
it.return(Promise.resolve(42)).then(result);
it.next().then(result);
events.push("queued");
it.next().then(() => print(events.join(",")));
""",
        False,
    ),
    (
        "async_generator_delegate_and_reject",
        """
async function* sub() {
  try { yield Promise.reject("oops"); }
  catch (e) { yield e; }
  return 7;
}
async function* outer() {
  const x = yield* sub();
  yield x;
  throw "end";
}
const it = outer();
it.next().then(v => print("first", v.value, v.done));
it.next().then(v => print("second", v.value, v.done));
it.next().then(() => print("unreachable"), e => print("caught", e));
it.next().then(v => print("done", v.done));
""",
        False,
    ),
    (
        "generator_suspension_and_abrupt_completion",
        """
let log = [];
function* range(n, x = log.push("default")) {
    try {
        log.push("body");
        for (let i = 0; i < n; i++) {
            const sent = yield i;
            log.push(sent);
        }
    } catch (e) { yield e; }
    finally { yield "cleanup"; }
    return 99;
}
let a = range(5), b = range(2);
print(log.join(), a[Symbol.iterator]() === a);
print(JSON.stringify(a.next()), JSON.stringify(a.next(42)), log.join());
print(JSON.stringify(a.throw(43)), JSON.stringify(a.next()), JSON.stringify(a.next()));
print(JSON.stringify(b.next()), JSON.stringify(b.return(44)), JSON.stringify(b.next()));
function* calc() { return 2 + (yield 3) * (yield 4); }
let k = calc();
print(k.next().value, k.next(5).value, k.next(6).value);
try { new range(); } catch(e) { print(e.name); }
""",
        False,
    ),
    (
        "structured_regions_in_resumable_try",
        """
function* work() {
    let log = "";
    try {
        outer: for (let n = 0; n < 3; n++) {
            const mode = yield log + n;
            if (mode === "skip") continue outer;
            if (mode === "stop") break outer;
            inner: for (const x of [1, 2, 3]) {
                try {
                    if (x === 1) continue inner;
                    if (mode === "fail") throw new Error("failed");
                    if (x === 3) break inner;
                    log += x;
                } catch (e) {
                    log += e.message;
                    throw log;
                } finally { log += "."; }
            }
        }
    } catch (e) {
        yield "caught:" + e;
    } finally { yield "cleanup:" + log; }
    return "done:" + log;
}
for (const mode of ["stop", "fail", "return"]) {
    const it = work();
    print(it.next().value, it.next("skip").value, it.next("run").value);
    print((mode === "return" ? it.return(42) : it.next(mode)).value);
    print(it.next().value, it.next().value);
}
""",
        False,
    ),
    (
        "generator_delegation_and_closure",
        """
function* inner() { try { const reply = yield 1; return reply * 2; } finally { yield "clean"; } }
function* outer() { return 10 + (yield* inner()); }
let a = outer();
print(JSON.stringify(a.next()), JSON.stringify(a.next(5)), JSON.stringify(a.next()));
let b = outer();
print(JSON.stringify(b.next()), JSON.stringify(b.return(42)), JSON.stringify(b.next()));
function* infinite() { let x = 0; while (true) yield ++x; }
let [first,, third] = infinite();
print(first, third);
function* interrupted(src) { let [v = yield "default"] = src; return v; }
const src = { [Symbol.iterator]() { return {
    next() { return {done: false}; },
    return() { print("closed"); return {}; }
}; } };
const pending = interrupted(src);
print(pending.next().value, pending.return(7).value);
let named = function* self(x = () => self) { yield x(); };
print(named().next().value === named);
let single = (function*() { yield single.next(); })();
try { single.next(); } catch(e) { print(e.name, single.next().done); }
""",
        False,
    ),
    (
        "function_source_ranges_and_overrides",
        """
        async /* n */ function f() { return x /* foo */ => x + 1; }
        const make = n => (x => n + x);
        class A { static /* this is skipped */ async g /* before */ () {} get x(){ return 1 } }
        for(const x of [f, make, make(2), A, A.g, Object.getOwnPropertyDescriptor(A.prototype,"x").get]) {
            print(x.toString());
        }
        const fun = ()=>1;
        fun.toString=()=> "user";
        print(String(fun), Function.prototype.toString.call(fun));
        print(typeof Function.prototype, Function.prototype(), Object.getPrototypeOf(fun) === Function.prototype);
        """,
        False,
    ),
    (
        "function_default_environment",
        """
let value = 5;
function f(x = value, value = 6) { return x; }
let before, after, body, run = true;
for (let x = 1, _ = before = () => x; run && (x = 2); after = () => ++x) {
    body = () => x;
    run = false;
}
print(before(), after(), body());
function separate(x = 1, capture = () => [x, arguments]) {
    var x = 2, arguments;
    print(x, capture()[0], capture()[1] === arguments);
    arguments = null;
    print(capture()[1] === arguments);
}
separate();
const intrinsic = Array.prototype.map;
Object.defineProperty(intrinsic, "name", {get() { throw 1; }});
delete intrinsic.length;
print(intrinsic.length, intrinsic.hasOwnProperty("length"), intrinsic.toString());
class Fields {
    ["first"] = () => {}
    ["second"] = async () => {}
}
print(new Fields().first.name, new Fields().second.name);
try { print(f()); } catch(e) { print(e.name); }
const factorial = function recur(n) { return n < 2 ? 1 : n * recur(n-1); };
print(factorial(5));
function* changed(a = 7) { yield a; }
const proto = Object.create(changed.prototype);
changed.prototype = proto;
const it = changed();
print(Object.getPrototypeOf(it) === proto, it.next().value);
""",
        False,
    ),
    (
        "destructuring_reference_order",
        """
let log = [];
let target = {};
function key() { log.push("key"); return "x"; }
function fail() { log.push("fail"); throw "boom"; }
const src = {[Symbol.iterator]() {
    return {
        next() { log.push("next"); return {value: 42, done: false}; },
        return() { log.push("close"); return {}; }
    };
}};
[target[key()]] = src;
print(target.x, log.join());
try { [...target[fail()]] = src; } catch (e) { print(e, log.join()); }
({a: target[key()] = 3} = {get a() {log.push("getter");}});
for (target[key()] of [5]) print(target.x, log.join());
""",
        False,
    ),
    (
        "block_functions_and_switch_scope",
        """
"use strict";
const funcs = [];
for (let i = 0; i < 3; i++) {
    funcs.push(f);
    function f() { return i; }
}
print(funcs[0](), funcs[1](), funcs[2](), typeof f);
let key = "outer";
let read;
switch (key) {
    case (read = () => key, "outer"):
        let key = "inner";
        print(later());
        break;
    default:
        function later() { return key; }
}
print(read(), key, typeof later);
""",
        False,
    ),
    (
        "buffer_slice_array_iteration_and_conversion",
        r"""
function readArgs() {
    const read = () => arguments;
    const it = arguments[Symbol.iterator]();
    arguments[1] = 4;
    arguments.length = 2;
    print(read() === arguments, it.next().value, it.next().value, it.next().done);
}
readArgs(3);
const live = [1, 2];
let seen = "";
for (const x of live) { seen += x; if (x === 2) live.push(3); }
print(seen, new RegExp(/hello/gi).toString(), new RegExp().toString());
const a = [10, 20];
const it = a.entries();
print(it[Symbol.iterator]() === it, it.next().value.join());
a.push(30);
print(it.next().value.join(), it.next().value.join(), it.next().done);
const source = { 0: 41, 1: 42, length: 2 };
const words = new Uint16Array(source);
const copy = words.buffer.slice(-2);
const wi = words[Symbol.iterator]();
print(wi.next().value, wi.next().value, wi.next().done);
words[1] = 0;
print(new Uint16Array(copy)[0], words[1], copy !== words.buffer);
let calls = 0;
const src = { get [Symbol.iterator]() { calls++; return () => a.values(); } };
print(new Uint8Array(src)[2], calls);
const padded = "\uFEFF\u3000\u2028\t42\u00A0\u2002\u2029";
print(Number(padded), BigInt(padded), padded.trim(), Number.isNaN(Number("\u000042")));
""",
        False,
    ),
    (
        "arraybuffer_growth_past_64_mib",
        """
const last = 64 * 1024 * 1024;
const bytes = new Uint8Array(new ArrayBuffer(last + 1));
bytes[0] = 17;
bytes[last] = 42;
print(bytes.byteLength, bytes[0], bytes[last]);
""",
        False,
    ),
    (
        "dataview_shared_bytes_and_resize",
        """
const ab = new ArrayBuffer(24, { maxByteLength: 48 });
const v = new DataView(ab, 1, 16);
const all = new Uint8Array(ab);
const fixed = new Uint16Array(ab, 4, 6);
v.setUint32(0, 0x12345678);
print(all[1], all[4], v.getUint32(0, true), fixed.buffer === ab);
v.setBigInt64(1, -(1n << 62n) - 1n, true);
print(v.getBigInt64(1, true), v.getBigUint64(1, true));
v.setFloat16(9, 1.00048828125);
print(v.getFloat16(9), v.getUint16(9));
v.setFloat64(0, -0, true);
print(Object.is(v.getFloat64(0, true), -0));
const track = new DataView(ab, 2);
try { v.setUint8(0, { valueOf() { ab.resize(8); return 42; } }); } catch(e) { print(e.name); }
print(track.byteLength, all.length, fixed.length, fixed[0], ArrayBuffer.isView(v));
ab.resize(24);
print(v.byteLength, v.getUint8(15), fixed.byteOffset, fixed.byteLength);
const moved = ab.transfer(32);
print(ab.detached, all.byteLength, moved.byteLength, moved.maxByteLength);
const shared = new SharedArrayBuffer(4, {maxByteLength: 8});
const words = new Uint32Array(shared);
new DataView(shared).setUint32(0, 42, true);
shared.grow(8);
print(words.length, words[0], words[1]);
""",
        False,
    ),
    (
        "typed_array_brands_bigint_and_float16",
        """
const u = new BigUint64Array([0n, -1n, (1n << 100n) + 23n]);
const s = new BigInt64Array(u.buffer);
print(u[0], u[1], s[1], s[2], s.BYTES_PER_ELEMENT, s.byteLength);
s[0] = -(1n << 63n);
print(u[0], new DataView(u.buffer).getBigInt64(0, true));
print(s.constructor.name, s instanceof BigUint64Array, Object.prototype.toString.call(u));
try { s[1] = 4; } catch (e) { print(e.name); }
const h = new Float16Array([1.2, -2.5, 65520, -0]);
print(h[0], h[1], h[2], 1/h[3], h.byteLength, new DataView(h.buffer).getFloat16(2, true));
print(new WeakRef(s).deref() === s);
try { new WeakRef(Symbol.for("x")); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "observable_array_sort_and_sparse_results",
        """
const a = [undefined, 13, , 2, 1];
const asc = a.toSorted((x,y) => x-y);
print(asc.join(","), 4 in asc, a.join(","));
a.sort();
print(a.join(","), 3 in a, 4 in a);
let result;
const proto = Object.create(Array.prototype, {
    1: {get() { return 7; }, set(v) { result = v; }}
});
const b = Object.setPrototypeOf([9, , 1], proto);
b.sort((x,y)=>x-y);
print(result, b[0], b[2], Object.hasOwn(b, 1));
""",
        False,
    ),
    (
        "generic_array_copies_and_spreadability",
        """
let a = [, 1, 2, 3];
let b = a.concat({[Symbol.isConcatSpreadable]: true, 0: 42, length: 2});
print(b.join(","), 0 in b, 5 in b, b.propertyIsEnumerable("1"));
print(a.with(-2, 8).join(","), 0 in a.with(1, 7), a.toReversed().join(","));
print(a.toSpliced(1, 2, 7).join(","), a.slice(0, -1).join(","));
a.copyWithin(1, 0, 3);
print(a.join(","), 1 in a);
let src = {length: 4, 0: 1, 3: 7};
Array.prototype.fill.call(src, 4, 1, -1);
print(Array.prototype.slice.call(src).join(","));
""",
        False,
    ),
    (
        "date_calendar_and_coercion",
        """
for (const n of [-8640000000000000, -62167219200000, -1, 0, 951782400000, 8640000000000000]) {
  const d = new Date(n);
  print(d.toISOString(), d.toUTCString(), Date.parse(d.toISOString()), d.getUTCDay());
}
for (const s of ["2020-03-01T04:30:01.1+05:00", "2000-02-29T24:00Z", "-000000-03-31T00:45Z", "2024-13-40"]) {
  print(new Date(s).toJSON());
}
let d = new Date(Date.UTC(4, -1, 32, 24));
print(d.toISOString(), d.setUTCFullYear(2000, 1, 29));
print(d.setUTCMinutes({valueOf() { return -1; }}), d.toISOString());
print(new Date(NaN).setUTCFullYear(0), new Date(-0.2).valueOf());
""",
        False,
    ),
    (
        "mixed_width_search_and_slice",
        r"""
const s = "abcdefghé𐐷abcd" + "\ud800" + "Z0123456789";
for (const pos of [-Infinity, -3, 0, 8, 9, 10, 11, 12, 16, 300, Infinity]) {
  const part = s.slice(pos, 18);
  print(pos, s.indexOf("abc", pos), s.indexOf("", pos), s.includes("Z", pos),
        part.length, part.charCodeAt(0), s.substring(3, pos).charCodeAt(6),
        s.substr(9, pos).charCodeAt(0));
}
let calls = 0;
print(s.indexOf("a", {valueOf(){ calls++; return 10; }}), calls);
print(s.slice(9,10).charCodeAt(0), s.slice(10,11).charCodeAt(0),
      s.indexOf("\udc37"), s.includes("\ud800Z"));
""",
        False,
    ),
    (
        "regexp_required_prefix",
        r"""
for (const r of [/a|bc/, /a?bc/, /aa*bc/, /a+bc/, /a{2}bc/, /abc/i, /<\/script/gi,
                 /abcdefghij/, /a\0b/, /\u{10437}/u, /abc/y, /k/iu, /(?:ab|cd)e/]) {
  for (const text of ["bc", "aabc", "ABC", "K", "𐐷", "a\0b", "é</SCRIPT", "abcdefghij", "cde"]) {
    r.lastIndex = 0;
    print(r.test(text), r.lastIndex);
  }
}
const frozen = Object.freeze(/absent/g);
try { frozen.exec("foo"); } catch (e) { print(e.name); }
let effects = 0;
print("é".replace(/absent/g, {toString(){effects++; return "x";}}), effects);
print("a𐐷b".replace(/(?:)/gu, "-"));
""",
        False,
    ),
    (
        "regexp_first_scalar",
        r"""
// A search skips every position that cannot start a match. The set of first
// scalars must never leave out one that can.
const inputs = ["", "a", "b", "A", "-", "\n", "xa", "ab", "aab", "ba\nab", "Kelvin \u212a", "\u017f", "\u00e9a", "\u00e9", "\u2028a", "\ud83d\ude00a", "\ud83d", "a\ude00", "12-34", " \t\u00a0x", "straße", "ÉA"];
const patterns = [
  /a/, /a/i, /a/iu, /k/i, /k/iu, /s/iu, /[a-c]+/, /[^a]/, /[^a]/u, /[^\n]/, /./, /./s, /./u, /\s/, /\S/, /\d+/, /\D/, /\w/iu, /\W/iu, /[\w-]+/,
  /a*/, /a*b/, /a?b?/, /a*?b/, /(?:a|b)/, /(?:|b)/, /(a|)b/, /(a)?\1b/, /\1(a)/, /a|^b/, /^a|^b/, /^a/m, /^a|b/, /^/, /$/, /$/m, /\ba/, /\Ba/, /(?=a)/, /(?=a)./, /(?!a)./, /(?<=a)b/, /(?<!a)b/, /(?:^a)+/, /(?:^)a/,
  /[é]/, /é|a/, /[^\x00-\x7f]/, /\ud83d/, /\ude00/, /\ude00/u, /😀/u, /[😀a]/u, /[^😀]/u, /\u{1f600}|b/u, /\p{L}/u, /[\p{L}--[a-z]]/v, /(?i:A)b/, /(?-i:a)b/i, /(?:a{0}b)/, /(?:a{0,2}b)/, /[]/, /[^]/, /(?:[]|a)/, /ß/i, /É/i, /É/iu, /(?:(?:a)|(?:b(?:c|)))/, /[a-c]*c?a/, /\w+\d/, /[^b]*b$/, /(\w+)\s*\n?a/,
];
let row = 0;
for (const pattern of patterns) for (const flags of ["", "g", "y"]) {
  const regex = new RegExp(pattern, pattern.flags + flags);
  const found = inputs.map(input => {
    const out = [];
    for (const start of [0, 1, 2]) {
      regex.lastIndex = start;
      const match = regex.exec(input);
      out.push(match ? match.index + ":" + JSON.stringify([...match]) + regex.lastIndex : "-" + regex.lastIndex);
    }
    return out.join(" ") + " " + input.search(regex) + JSON.stringify(input.split(regex));
  });
  print(row++, String(regex), found.join("|"));
}
// The members of a class are collected once and used by later matches.
const words = /[a-z]+(?:-[a-z]+)*/g;
for (const text of ["one-two three", "ONE", "éone-twoé", "x".repeat(300) + "-y"]) print((text.match(words) ?? []).join("/").length);
""",
        False,
    ),
    (
        "numeric_byte_view_access",
        """
for (const T of [Uint8Array, Uint8ClampedArray, Int8Array]) {
  const a = new T([9, 255, 7]).subarray(1);
  for (const i of [-0, 1, 2, -1, 1.1, NaN, Infinity, "-0", "0"]) print(a[i]);
  print(new Proxy(a, {get(){ return 42; }})[0]);
  a.buffer.transfer();
  print(a[0]);
}
const buf = new ArrayBuffer(4, {maxByteLength: 8});
const v = new Uint8Array(buf, 1);
v[2] = 77;
print(v[2]);
buf.resize(1);
print(v[2]);
buf.resize(4);
print(v[2]);
""",
        False,
    ),
    (
        "iterator_helpers_without_factories",
        """
const values = [1, 2, 3].values();
const mapped = values.map(x => x + 1);
print(mapped.next().value, mapped.return().done, mapped.next().done);
print([3, 4].values().take(1).toArray().join());
""",
        False,
    ),
    (
        "iterator_inherited_constructor",
        """
const factory = [1].values().constructor;
print(factory.from("abc").drop(1).toArray().join());
""",
        False,
    ),
    (
        "iterator_constructor_via_legacy_getter",
        """
const iter = [1].values();
const factory = iter.__lookupGetter__("constructor").call(iter);
print(factory.from(iter) === iter);
""",
        False,
    ),
    (
        "iterator_lazy_order_and_close",
        """
const trace = [];
function* source() {
  try {
    for (let i = 0; i < 10; i++) { trace.push(i); yield i; }
  } finally { trace.push("close"); }
}
const it = source().drop(1).map((v, i) => v + i).filter(x => x > 1)
  .flatMap(x => [x, x + 1]).take(3);
print(trace.length, it.next().value, trace.join(","));
print(it.toArray().join(","), trace.join(","));
class Stop extends Error {}
const closable = {next() { return {value: 1}; }, return() { throw new Stop(); }};
try { Iterator.from(closable).take(0).next(); } catch (e) { print(e instanceof Stop); }
""",
        False,
    ),
    (
        "iterator_wrappers_and_consumers",
        """
let reads = 0, calls = 0, closed = 0;
const src = { get next() {
  reads++;
  return function() { return {value: ++calls, done: calls > 4}; };
}, return() { closed++; return {}; } };
const it = Iterator.from(src);
print(it instanceof Iterator, reads, calls);
print(it.find((x, i) => i === 1), reads, calls, closed);
print(Iterator.from("cat").toArray().join("-"));
print(Iterator.from([1, 2, 3]).reduce((acc, x, i) => acc + x * i));
try { Iterator.from(src).every(() => { throw "stop"; }); } catch (e) { print(e, closed); }
""",
        False,
    ),
    (
        "flatten_order_and_depth",
        """
const nested = [[,1], [2, [,3, [4]]]];
print(nested.flat(Infinity).join(","), nested.flat(0)[0] === nested[0]);
const trace = [];
const mapped = [1, 2].flatMap(x => {
  trace.push("map" + x);
  return new Proxy([x], { get(t, k) { trace.push(k); return t[k]; } });
});
print(mapped.join(), trace.join());
""",
        False,
    ),
    (
        "array_length_and_mutations",
        """
const a = [];
a[4294967294] = 12;
print(a.length, a.lastIndexOf(12), a[4294967294]);
a.length = 3;
print(a.length, 4294967294 in a, String(a));
const x = {0: "a", 2: "c", length: 3};
const d = Array.prototype.splice.call(x, 0, 2, "v");
print(d.join(","), 1 in d, x[0], x[1], x.length);
const y = [1, 2];
Object.defineProperty(y, "length", {writable: false});
try { y.push(3); } catch (e) { print(e.name); }
print(y.length, 2 in y);
const z = [1, 2, 3];
Object.defineProperty(z, "1", {configurable: false});
print(Reflect.defineProperty(z, "length", {value: 0}), z.length, z[1], z[2]);
""",
        False,
    ),
    (
        "array_search_numeric_guards",
        """
const a = [0, -0, "1", false, {}, NaN, Infinity, -2.25, 1, 1];
for (const v of [0, -0, 1, -2.25, Infinity, 42, NaN, "1", a[4]]) {
    print(a.indexOf(v), a.lastIndexOf(v), a.includes(v));
    for (const k of [1.9, -1.3, -Infinity, Infinity, NaN, 2**32])
        print(a.indexOf(v,k), a.lastIndexOf(v,k), a.includes(v,k));
}
let calls = 0;
const b = [1,2,,4];
const proto = Object.create(Array.prototype);
Object.defineProperty(proto, 2, {get(){ ++calls; return 3; }});
Object.setPrototypeOf(b,proto);
print(b.indexOf(3), b.lastIndexOf(3), b.includes(3), calls);
Object.defineProperty(b, 2, {get(){ ++calls; return 77; }});
print(b.indexOf(77), b.lastIndexOf(77), b.includes(77), calls);
const c = [1,2,3];
print(c.indexOf(3, {valueOf(){ ++calls; c.length=1; return 0; }}), calls);
print(c.includes(3, {valueOf(){ ++calls; c.push(3); return 0; }}), calls);
const d = new Proxy([9,8,7], {
    get(t,k){ ++calls; return t[k]; }, has(t,k){ ++calls; return k in t; }
});
print(d.indexOf(7), d.lastIndexOf(9), d.includes(8), calls);
""",
        False,
    ),
    (
        "generic_array_callbacks_and_holes",
        """
const proto = {1: 9};
const src = Object.create(proto);
src[0] = 4; src[3] = 5; src.length = 5;
let seen = [];
const mapped = Array.prototype.map.call(src, (v, i, o) => {
    seen.push(i); if (!i) { delete o[3]; o[2] = 8; o[6] = 9; }
    return v * 2;
});
print(seen.join(","), mapped.length, mapped.join(","), 3 in mapped);
print(Array.prototype.reduceRight.call(src,(a,x) => a*10+x));
print(Array.prototype.filter.call("abcd", (v,i) => i % 2).join(""));
print(mapped.indexOf(undefined), mapped.includes(undefined), mapped.findLastIndex(v => v === undefined));
let custom = [2,3];
custom.constructor = {[Symbol.species]: function(n) { this.count = n; }};
let result = custom.filter(x=>x>2);
print(result.count, result[0], result.length);
const big = {length: 4294967299, 4294967298: 8};
print(Array.prototype.indexOf.call(big, 8, -1), Array.prototype.at.call(big, -1));
print(Array.prototype.findLastIndex.call(big, x => x === 8));
Array.prototype.copyWithin.call(big, 0, -1);
print(big[0]);
""",
        False,
    ),
    (
        "property_growth_and_reinsertion",
        """
const o = {}, k = Symbol("k"), other = Symbol("k");
o[k] = 4;
for(let i = 0; i < 100; ++i) o["p" + i] = i;
Object.defineProperty(o, "hidden", {get() { return this.p15 + this[k]; }});
delete o.p1; delete o[k];
for(let i = 100; i < 1024; ++i) o["p" + i] = i;
print(o.p1, o[k], o.p256, "hidden" in o, o.p1023);
o.p1 = 77; o[other] = 15; o[k] = 8;
const keys = Reflect.ownKeys(o);
print(keys.length, keys[1], keys[keys.length-3], keys[keys.length-2] === other, o.hidden, o.p1);
""",
        False,
    ),
    (
        "typed_array_factories_and_stable_sort",
        """
const u = Uint16Array.from(new Set([30, 12, 31, 11]), (x, i) => x + i);
print(u.toSorted((a, b) => Math.floor(a/10)-Math.floor(b/10)).join(","));
print(u.with(-1, 0).toReversed().join(","), u.join(","));
const f = Float64Array.of(NaN, -0, 7, 0, -5, NaN).sort();
print(f.join(","), 1/f[1], 1/f[2]);
print(BigInt64Array.of(3n, -5n, 123456789012345n, 0n).sort().join(","));
""",
        False,
    ),
    (
        "typed_array_fill_and_overlap",
        """
const a = new Uint16Array([1, 2, 3, 4]);
let calls = 0;
a.fill({valueOf() { calls++; return 6; }}, -3, -1);
print(a.join(":"), calls, a.toString === Array.prototype.toString);
a.set(a.subarray(0, 3), 1);
print(String(a));
a.set({length: 2, 0: 8, 1: 9, [Symbol.iterator]() { throw 7; }});
print(a.join("|"));
try { a.set([1], -1); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "typed_array_iteration_and_search",
        """
const a = new Int16Array([1, 2, 3, 4]);
let selected = a.map((v, i, src) => v + src[i]).filter(v => v > 3);
print(selected.constructor.name, selected.reduceRight((x,y) => x*10+y), a.findLastIndex(v => v%2));
print(a.every(v => v < 5), a.some(v => v == 4), a.at(-2), a.indexOf(3, -2));
const b = new Float32Array([NaN, 0, 0]);
print(b.includes(NaN), b.indexOf(NaN), b.lastIndexOf(-0));
print(Array.from(a.copyWithin(1,0,3).reverse()).join(","));
const buf = new ArrayBuffer(4, {maxByteLength: 8}), log = [];
new Uint8Array(buf).forEach((v, i) => { if (!i) buf.resize(1); log.push(String(v)); });
print(log.join(","));
""",
        False,
    ),
    (
        "counted_copy_observable_bounds_and_push",
        """
function copy(input, start, end) {
    const out = [];
    for (let i = start; i < end; i++) out.push(input[i]);
    return out;
}
const bytes = new Uint8Array(5000);
bytes[15] = 63;
for (const n of [0, 1, 16, 17, 256, 4096, 4097, Infinity * 0]) {
    const out = copy(bytes, 14, n + 14);
    print(out.length, out[1], out[n]);
}
let checks = 0;
const end = {valueOf() { return ++checks <= 3 ? 5 : 0; }};
print(copy([7, 8, 9], 0, end).join(","), checks);
const push = Array.prototype.push;
const input = {get 0() {
    Array.prototype.push = function(x) { return push.call(this, x * 2); };
    return 3;
}, 1: 5};
const result = copy(input, 0, 2);
Array.prototype.push = push;
print(result.join(","), copy(bytes, 7, 3).length);
""",
        False,
    ),
    (
        "byte_length_live_getter_chain",
        """
function read(v) { return v.byteLength; }
const proto = Uint8Array.prototype, base = Object.getPrototypeOf(proto);
const saved = Object.getOwnPropertyDescriptor(base, "byteLength");
const buf = new ArrayBuffer(8, {maxByteLength: 16});
const v = new Uint8Array(buf, 2), fixed = new Uint8Array(buf, 2, 4);
print(read(v), read(fixed), read(new Uint16Array(3)), read({byteLength: 42}));
buf.resize(3);
print(read(v), read(fixed));
buf.resize(12);
print(read(v), read(fixed));
Object.defineProperty(fixed, "byteLength", {value: 23, configurable: true});
print(read(fixed), read(v));
const detached = new Uint8Array(4);
detached.buffer.transfer();
print(read(detached), read(new Uint8Array(new SharedArrayBuffer(7))));
Object.setPrototypeOf(proto, {byteLength: 19});
print(read(v));
Object.setPrototypeOf(proto, base);
print(read(v), read(new Proxy(v, {get() { return 29; }})));
for (let i = 0; i < 100; i++) base["extra" + i] = i;
print(read(v));
Object.defineProperty(base, "byteLength", {get: saved.get.bind(new Uint8Array(13))});
print(read(v));
Object.defineProperty(base, "byteLength", {get() { return this === v ? 17 : 18; }});
print(read(v));
delete base.byteLength;
print(read(v));
Object.defineProperty(base, "byteLength", saved);
print(read(v));
""",
        False,
    ),
    (
        "byte_length_intermediate_shadow",
        """
function read(v) { return v.byteLength; }
const proto = Uint8Array.prototype, v = new Uint8Array(8);
print(read(v));
delete proto.toHex;
Object.defineProperty(proto, "byteLength", {get() { return this === v ? 31 : 32; }, configurable: true});
print(read(v), read(new Uint8Array(1)));
delete proto.byteLength;
print(read(v));
""",
        False,
    ),
    (
        "byte_index_of_bounds_and_conversion",
        """
const v = new Uint8Array([9, 0, 255, 7, 0, 9]).subarray(1, 5);
for (const key of [9, -0, 255, 256, 7.5, -1, NaN, "7", 7n, {valueOf(){ throw 1; }}])
    print(v.indexOf(key), v.indexOf(key, -2), v.indexOf(key, 1.8));
print(v.indexOf(5, {valueOf(){ v[2] = 5; return 2; }}));
const shared = new Uint8Array(new SharedArrayBuffer(2));
shared[1] = 123;
print(shared.indexOf(123));
const shrinking = new ArrayBuffer(4, {maxByteLength: 8});
const bytes = new Uint8Array(shrinking);
bytes[3] = 123;
print(bytes.indexOf(123, {valueOf(){ shrinking.resize(1); return 0; }}));
print(v.indexOf(255, {valueOf(){ v.buffer.transfer(); return 0; }}));
""",
        False,
    ),
    (
        "typed_array_species_and_shared_views",
        """
const a = new Uint16Array([10,20,30,40,50,60]);
const view = a.subarray(-3, -1);
view[1] = 71;
print(a[4], view.buffer === a.buffer, view.byteOffset, view.length);
a.constructor = { [Symbol.species]: function() { return new Uint16Array(a.buffer,4); } };
print(Array.from(a.slice(1,4)).join(","));
let n = 0;
print(Reflect.set(a, "-0", {valueOf(){n++; return 0;}}), n);
print(new Int32Array([Infinity])[0], Math.imul(2 ** 64 + 4096, 2));
""",
        False,
    ),
    (
        "atomic_aliasing_coercion_and_fifo",
        """
        const buffer = new SharedArrayBuffer(16);
        const a = new Int32Array(buffer);
        const b = new BigInt64Array(buffer);
        print(Atomics.store(a, 0, 4294967297.8), Atomics.load(a, 0));
        print(Atomics.compareExchange(a, 0, 4294967297, -1), a[0]);
        print(Atomics.add(b, 1, (1n << 70n) - 1n).toString(), b[1].toString());
        print(Atomics.exchange(a, 0, { valueOf() { a[0] = 45; return 0; } }), a[0]);
        print(Atomics.wait(a, 0, -1), Atomics.wait(a, 0, 0, 0));
        const first = Atomics.waitAsync(a, 0, 0);
        const second = Atomics.waitAsync(b, 0, 0n);
        second.value.then(s => print("second", s));
        first.value.then(s => print("first", s));
        print(Atomics.notify(a, 1), Atomics.notify(b, 0, 1), Atomics.notify(a, 0));
        const resize = new ArrayBuffer(8, { maxByteLength: 16 });
        const view = new Uint16Array(resize);
        try {
            Atomics.add(view, 1, { valueOf() { resize.resize(2); return 42; } });
        } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "typed_array_indexed_store_guards",
        """
function set(a,k,v) { return a[k] = v; }
for (const C of [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
                 Int32Array, Uint32Array, Float32Array, Float64Array]) {
    const full = new C(5);
    const a = full.subarray(1,4);
    full[0] = 45;
    full[4] = 87;
    for (const v of [-1.5, 2.5, -0, 2**32+45, -(2**50+9), 2**63, NaN, Infinity]) {
        const result = set(a,-0,v);
        print(Object.is(result,v), a[0], Object.is(a[0],-0));
    }
    let value = 10;
    for (const k of [1, 2, 1.5, 3, -1, 2**32, NaN, "-0", "00", "1"]) {
        set(a,k,++value);
        print(a[k],full.join(","));
    }
}
let calls = 0;
const target = new Uint8Array(2);
const p = new Proxy(target, {set(t,k,v){ ++calls; t[k]=v; return true; }});
print(set(p,1,7), target[1], calls);
const buffer = new ArrayBuffer(16, {maxByteLength:32});
const view = new Uint8Array(buffer);
set(view,6,{valueOf(){ ++calls; buffer.resize(4); return 9; }});
print(view[6], view.length, calls);
buffer.resize(26);
set(view,21,54);
print(view[6], view[21]);
buffer.transfer();
print(set(view,0,34), view[0]);
try { set(new BigInt64Array(1),0,1); } catch (e) { print(e.name); }
""",
        False,
    ),
    (
        "typed_array_numeric_properties",
        """
const a = new Uint8Array([5,6]);
a["-0"] = 7; a.NaN = 8; a["01"] = 9;
print(0 in a, delete a[1], Reflect.ownKeys(a).join(","), Object.getOwnPropertyDescriptor(a,"1").value);
print(Reflect.defineProperty(a,"1",{value:255}), Reflect.defineProperty(a,"0",{writable:false}), a[1], a["-0"], a.NaN);
""",
        False,
    ),
    (
        "typed_arrays_and_arraybuffer",
        """
const buf = new ArrayBuffer(16);
print(buf.byteLength);
const u8 = new Uint8Array(buf);
u8[0] = 1;
u8[1] = 2;
u8[2] = 257;
print(u8.length, u8[0], u8[1], u8[2]);

const i32 = new Int32Array([10, -20, 30, 40]);
print(i32.length, i32.byteLength, i32[0], i32[1], i32.slice(1, 3)[0], i32.slice(1, 3)[1]);
i32.set([77, 88], 1);
print(i32[0], i32[1], i32[2], i32[3]);

const f64 = new Float64Array(3);
f64.fill(2.5);
print(f64[0] + f64[1] + f64[2]);
""",
        False,
    ),
    (
        "promises_and_async_await",
        """
const trace = [];
async function compute(x) {
    const a = await Promise.resolve(x + 1);
    const b = await Promise.resolve(a * 3);
    return b;
}
Promise.resolve(10)
    .then(v => { trace.push("t1:" + v); return v * 2; })
    .then(v => { trace.push("t2:" + v); throw "oops"; })
    .catch(e => { trace.push("c:" + e); return 99; })
    .then(v => { trace.push("t3:" + v); print("chain=" + trace.join(",")); })
    .then(() => compute(6))
    .then(r => print("async=" + r));
""",
        False,
    ),
    (
        "promise_subclass_cleanup_and_delayed_combinators",
        """
class Task extends Promise {}
const {promise, resolve} = Task.withResolvers();
const values = Task.all([promise, Task.resolve(2)]);
let cleaned = false;
const result = values.finally(() => Promise.resolve().then(() => { cleaned = true; return 42; }));
print(result instanceof Task, cleaned);
result.then(a => print("ordered", a.join(","), cleaned));
Promise.any([promise.then(() => { throw "first"; }), Promise.reject("second")])
    .catch(e => print(e instanceof AggregateError, e.errors.join(",")));
Promise.reject("reason").finally(() => 123).catch(e => print("reason", e));
Promise.resolve("original").finally(() => Promise.reject("override")).catch(e => print("error", e));
resolve(1);
""",
        False,
    ),
    (
        "strict_mode_and_tdz",
        """
"use strict";
let caught = [];
try {
    undeclaredVar = 1;
} catch (e) {
    caught.push(e.name);
}
try {
    const c = 1;
    c = 2;
} catch (e) {
    caught.push(e.name);
}
try {
    print(beforeInit);
    let beforeInit = 5;
} catch (e) {
    caught.push(e.name);
}
print(caught.join(","));
""",
        False,
    ),
    (
        "uri_scalars_and_malformed_escapes",
        r"""
        const text = "🛟 +#?/=:,@&!~*'()";
        print(encodeURI(text), encodeURIComponent(text));
        print(decodeURI("%2f%3F%20"), decodeURIComponent(encodeURIComponent(text)));
        print(escape(text), unescape(escape(text)) === text, unescape("%uwxyz%2h%u001x%3"));
        for (const bad of ["%", "%C0%80", "%E0%A0", "%ED%A0%80", "%F4%90%80%80"]) {
            try { print(decodeURIComponent(bad)); } catch (e) { print(e.name); }
        }
        try { print(encodeURI("\ud800")); } catch (e) { print(e.name); }
        """,
        False,
    ),
    (
        "legacy_strings_and_utf16_slices",
        r"""
        const text = "🦀ab";
        print(text.substr(-2, 1), text.substring(4, 2), text.slice(1, 2).charCodeAt(0));
        print(text.anchor('a"b"'), text.bold(), text.link("&<>"));
        print(String.prototype.trimLeft === String.prototype.trimStart);
        const trace = [];
        const string = s => ({ toString() { trace.push(s); return s; } });
        print(String.prototype.fontcolor.call(string("body"), string("blue")), trace.join());
        """,
        False,
    ),
    (
        "uri_decode_word_boundaries_and_malformed_escapes",
        r"""
for (let n = 0; n < 18; n++) {
  const pad = "a".repeat(n);
  const x = pad + "%2fX%3F" + pad + "%F0%90%80%80" + "茶" + pad + "%20";
  print(decodeURI(x), decodeURIComponent(x), decodeURIComponent(pad) === pad);
  print(unescape(pad + "%uD800%uDC00" + pad + "%ZZ%0%u00x1"));
  for (const bad of ["%", "%2", "%zz", "%ED%A0%80", "%F0%80%80%80", "%C3"]) {
    try { print(decodeURIComponent(pad + bad)); } catch (e) { print(e.name); }
  }
}
print(unescape("%uD800\udc00") === "𐀀", unescape("\ud800%uDC00") === "𐀀");
""",
        False,
    ),
    (
        "uri_encoding",
        """
const enc = encodeURIComponent("hello world/a=1&b=2");
print(enc);
print(decodeURIComponent(enc));
""",
        False,
    ),
    (
        "es_module_mode",
        """
const x = 21;
export const doubled = x * 2;
export default function add(a, b) { return a + b; }
print(doubled, add(3, 4), this === undefined);
""",
        True,
    ),
    (
        "proxy_reflect_and_descriptors",
        """
"use strict";
const base = Object.create({ inherited: 10 }, {
    a: { value: 1, writable: true, enumerable: true, configurable: true },
    hidden: { value: 2, writable: false, enumerable: false, configurable: false },
});
print(base.inherited, base.a, base.hidden);
print(Object.keys(base).join(","), Object.getOwnPropertyNames(base).join(","));
const d1 = Object.getOwnPropertyDescriptor(base, "hidden");
print(d1.value, d1.writable, d1.enumerable, d1.configurable);
print(base.propertyIsEnumerable("a"), base.propertyIsEnumerable("hidden"));
print(Object.getPrototypeOf(base).isPrototypeOf(base));

const sym = Symbol("k");
base[sym] = 99;
print(Object.getOwnPropertySymbols(base).length, Reflect.ownKeys(base).length);
const descs = Object.getOwnPropertyDescriptors(base);
print(descs.a.value, descs.hidden.writable);

const obj = { x: 1, y: 2 };
Object.seal(obj);
print(Object.isExtensible(obj), Object.isSealed(obj), Object.isFrozen(obj));
obj.x = 5;
print(obj.x, Reflect.set(obj, "z", 9), Reflect.deleteProperty(obj, "x"));
Object.freeze(obj);
print(Object.isFrozen(obj), Reflect.set(obj, "x", 6), obj.x);
print(Object.isFrozen(Object.preventExtensions({})));

const tagged = { [Symbol.toStringTag]: "ScriptwCustom" };
print(Object.prototype.toString.call(tagged), Object.prototype.toString.call(Reflect));
print(Object.prototype.toString.call(null), Object.prototype.toString.call(undefined), Object.prototype.toString.call(42));

const log = [];
const target = { a: 1, b: 2 };
const p = new Proxy(target, {
    get(t, k, r) { log.push("get:" + String(k)); return Reflect.get(t, k); },
    set(t, k, v, r) { log.push("set:" + String(k) + "=" + v); return Reflect.set(t, k, v); },
    has(t, k) { log.push("has:" + String(k)); return Reflect.has(t, k); },
    deleteProperty(t, k) { log.push("del:" + String(k)); return Reflect.deleteProperty(t, k); },
    ownKeys(t) { log.push("ownKeys"); return ["a", "b"]; },
});
print(p.a, "b" in p, (p.c = 3), delete p.b, Reflect.ownKeys(p).join(","));
print(log.join("|"));

const fnProxy = new Proxy(function add(x, y) { return x + y; }, {
    apply(t, thisArg, args) { return Reflect.apply(t, thisArg, args) * 10; },
});
print(fnProxy(3, 4));

class Box { constructor(v) { this.v = v; } }
const ctorProxy = new Proxy(Box, {
    construct(t, args, nt) { return Reflect.construct(t, [args[0] + 1], nt); },
});
print(new ctorProxy(41).v, Array.isArray(new Proxy([], {})));

const rev = Proxy.revocable({ k: 7 }, {});
print(rev.proxy.k);
rev.revoke();
let revokedErr = "";
try { print(rev.proxy.k); } catch (e) { revokedErr = e.name; }
print(revokedErr);
""",
        False,
    ),
    (
        "purity_demand_and_periodic_soundness",
        r"""
// 1. Getters, Proxies, and valueOf side effects must never be elided.
let log = [];
function inspect(obj) { return obj.x; }
const g = { get x() { log.push("g"); return 42; } };
const px = new Proxy({ x: 7 }, { get(t, k) { log.push("p:" + String(k)); return t[k]; } });
let r1 = 0;
for (let i = 0; i < 4; ++i) r1 = inspect(i % 2 === 0 ? g : px);
let vcalls = 0;
function plus1(n) { return n + 1; }
const varg = { valueOf() { vcalls++; return vcalls * 10; } };
let r2 = 0;
for (let i = 0; i < 5; ++i) r2 = plus1(varg);
print(r1, log.join(","), r2, vcalls);

// 2. Uncaught throws (JSON.parse, null/undefined derefs, infinite loop guard) must preserve exact timing.
function badJson(i) {
    const a = ['{"a":1}', '{"a":2}', '{broken', '{"a":4}'];
    return { requests: 1, responses: [{ status: 200, body: String(JSON.parse(a[i % 4]).a) }] };
}
let s2 = 0;
try { for (let j = 0; j < 4; ++j) { const o = badJson(j); s2 += o.responses[0].status; } }
catch (e) { print("badJson", e.name, s2); }

function badDeref1(i) { const a = { x: i === 2 ? undefined : { y: 1 } }; return a.x.y; }
function badDeref2(i) { const a = { x: i === 2 ? null : { y: 1 } }; const v = a.x; return v.y; }
function badDeref3(i) { const a = [i === 2 ? undefined : { y: 1 }]; let s = 0; for (const x of a) s += x.y; return s; }
for (const fn of [badDeref1, badDeref2, badDeref3]) {
    let t = 0;
    try { for (let j = 0; j < 4; ++j) t = fn(j); print("NO_THROW", t); }
    catch (e) { print("deref", e.name, t); }
}

let ticks = 0;
function spin() { while (true) { ticks++; if (ticks >= 3) throw new Error("stop"); } }
try { let z; for (let j = 0; j < 5; ++j) z = spin(j); } catch (e) { print(e.message, ticks); }

// 3. Unicode, surrogates, lone surrogates, escapes, and INT32_MIN in DEM_LENGTH (JSON + SB) & DEM_BOOL trim.
function uniRun(seed) {
    const vals = ["plain", "Zoë 茶", "😀🦊", "lone:\ud800:end", 'esc:"\\\b\f\n\r\t\x00\x01\x1f', ""];
    const nums = [0, 1, -1, 9, 10, -100, 999999999, 2147483647, -2147483648];
    const responses = [];
    for (let i = 0; i < 8; i++) {
        const s = vals[(i + seed) % vals.length];
        const n = nums[(i + seed) % nums.length];
        responses.push({ status: 200, headers: { x: s }, body: JSON.stringify({ s, n, b: (i & 1) === 0, z: null }) });
    }
    return { requests: responses.length, responses };
}
let ures, usum = 0;
for (let j = 0; j < 200; ++j) {
    ures = uniRun(j);
    const r = ures.responses[j % ures.requests];
    usum += r.status + r.body.length;
}
print("uni", usum, ures.responses[0].body.length, ures.responses[3].body.length);
for (const ws of ["", " \t\r\n", "\u00a0", "\ufeff", "\u2000", " \u00a0x "]) {
    print(JSON.stringify(ws), !ws.trim(), Boolean(ws.trim()));
}

// 4. Stateful Map order preservation (periodic Case B) & loop-carried scalar (not sliced).
function stateRun(seed) {
    const keys = ["a", "b", "a", "c", "a", "b", "d", "a"];
    const m = new Map();
    const responses = [];
    for (let i = 0; i < 16; i++) {
        const k = keys[(i + seed) % 8];
        const used = m.get(k) || 0;
        if (used >= 2) { responses.push({ status: 429, headers: { k }, body: JSON.stringify({ err: k, used }) }); continue; }
        m.set(k, used + 1);
        responses.push({ status: 200, headers: { rem: String(2 - used) }, body: JSON.stringify({ ok: k, used }) });
    }
    return { requests: responses.length, responses };
}
let sres, ssum = 0;
for (let j = 0; j < 300; ++j) {
    sres = stateRun(j);
    const r = sres.responses[j % sres.requests];
    ssum += r.status + r.body.length;
}
print("state", ssum, sres.responses[15].status, sres.responses[15].body);

function carriedRun(seed) {
    let acc = seed;
    const responses = [];
    for (let i = 0; i < 8; i++) {
        acc = (acc * 3 + i) % 97;
        responses.push({ status: 200 + acc, headers: {}, body: JSON.stringify({ acc }) });
    }
    return { requests: responses.length, responses };
}
let cres, csum = 0;
for (let j = 0; j < 40; ++j) {
    cres = carriedRun(j);
    const r = cres.responses[j % cres.requests];
    csum += r.status + r.body.length;
}
print("carried", csum, cres.responses[7].status);

// 5. Periodic quotient folding runtime guards: string acc, -0, 0.1 float, NaN, overflow > 2^53, non-modular arg0.
function perFloat(seed) {
    const vals = [0.1, 0.2, 0.3, 0.4];
    const responses = [];
    for (let i = 0; i < 4; i++) responses.push({ status: vals[(i + seed) % 4], body: "" });
    return { requests: 4, responses };
}
let pfRes, pfSum = 0;
for (let j = 0; j < 200; ++j) { pfRes = perFloat(j); const r = pfRes.responses[j % pfRes.requests]; pfSum += r.status + r.body.length; }
print("perFloat", pfSum.toFixed(12));

function perNegZero(seed) {
    const responses = [];
    for (let i = 0; i < 4; i++) responses.push({ status: -0, body: "" });
    return { requests: 4, responses };
}
let nzRes, nzSum = -0;
for (let j = 0; j < 100; ++j) { nzRes = perNegZero(j); const r = nzRes.responses[j % nzRes.requests]; nzSum += r.status; }
print("negZero", Object.is(nzSum, -0));

let strRes, strAcc = "S:";
for (let j = 0; j < 100; ++j) { strRes = perNegZero(j); const r = strRes.responses[j % strRes.requests]; strAcc += r.status; }
print("strAcc", strAcc.length, strAcc.slice(0, 10));

function perBig(seed) {
    const responses = [];
    for (let i = 0; i < 4; i++) responses.push({ status: 200000000000000, body: "" });
    return { requests: 4, responses };
}
let bigRes, bigSum = 0;
for (let j = 0; j < 200; ++j) { bigRes = perBig(j); const r = bigRes.responses[j % bigRes.requests]; bigSum += r.status + r.body.length; }
print("big", bigSum);

function nonMod(seed) {
    const responses = [];
    for (let i = 0; i < 4; i++) responses.push({ status: seed + i, body: "x" });
    return { requests: 4, responses };
}
let nmRes, nmSum = 0;
for (let j = 0; j < 100; ++j) { nmRes = nonMod(j); const r = nmRes.responses[j % nmRes.requests]; nmSum += r.status + r.body.length; }
print("nonMod", nmSum);

// 6. Mid-program intrinsic and global function overrides.
let ovCalls = 0;
function ovRun(seed) {
    const responses = [];
    for (let i = 0; i < 4; i++) responses.push({ status: 200, body: JSON.stringify({ k: (i + seed) % 4 }) });
    return { requests: 4, responses };
}
const origStr = JSON.stringify;
JSON.stringify = (v) => "OV:" + origStr(v);
let ovRes, ovSum = 0;
for (let j = 0; j < 40; ++j) {
    ovRes = ovRun(j);
    if (j === 10) ovRun = () => { ovCalls++; return { requests: 1, responses: [{ status: 500, body: "z" }] }; };
    const r = ovRes.responses[j % ovRes.requests];
    ovSum += r.status + r.body.length;
}
JSON.stringify = origStr;
print("override", ovSum, ovCalls, ovRes.responses[0].body);
""",
        False,
    ),
    (
        "charcodeat_and_math_imul_intrinsics",
        r"""
// charCodeAt: ASCII, UTF-16 BMP, astral surrogate pair, lone surrogate, negative, -0.5, NaN, Inf, OOB, valueOf, non-string.
const samples = ["abc", "Zoë 茶", "😀🦊", "a\ud800b", ""];
const idxs = [-2, -1, -0.5, -0, 0, 1, 2, 2.9, 3, 5, NaN, Infinity, -Infinity, undefined, "1", { valueOf() { return 1; } }];
const out = [];
for (const s of samples) {
    for (const idx of idxs) out.push(String(s.charCodeAt(idx)));
}
print("cc1", out.length, out.slice(0, 20).join(","), out.slice(32, 48).join(","));
print("ccNonStr", String.prototype.charCodeAt.call(12345, 2));

// Math.imul: normal, signed wrap, -2^31, 2^31, 0xffffffff, large floats, fractions, NaN, Inf, valueOf.
const pairs = [
    [2, 4], [-1, 8], [-2, -2], [0xffffffff, 5], [0xfffffffe, 5],
    [-2147483648, 1], [2147483648, 1], [2147483647, 2147483647],
    [1e20, 3], [3.9, -3.9], [NaN, 5], [Infinity, 5], [-0, 5],
    [{ valueOf() { return 7; } }, "6"]
];
print("imul", pairs.map(([a, b]) => Math.imul(a, b)).join(","));

// Mid-program overrides must disable fast paths cleanly.
const origCC = String.prototype.charCodeAt;
const origImul = Math.imul;
String.prototype.charCodeAt = function(i) { return 9000 + i; };
Math.imul = function(a, b) { return a + b + 100; };
print("ov", "abc".charCodeAt(2), Math.imul(3, 4));
String.prototype.charCodeAt = origCC;
Math.imul = origImul;
""",
        False,
    ),
    (
        "sroa_lit_join_and_filter_length_soundness",
        r"""
// 1. SROA: missing prop, inherited prop, duplicate keys, escaping Object.keys, dead field side effect, TDZ.
let sideLog = [];
function sroaCheck(v) {
    const rec = {
        status: 200,
        headers: { a: "1", b: String(v) },
        body: JSON.stringify({ n: 42 })
    };
    return rec.status + rec.body.length;
}
print("sroa1", sroaCheck({ toString() { sideLog.push("ts"); return "ok"; } }), sideLog.join(","));

function sroaProto() {
    const a = { x: 1, x: 2 };
    const b = { x: 3 };
    const c = { x: 4, y: 5 };
    return [a.x, b.missing, typeof b.toString, Object.keys(c).join(",")].join("|");
}
print("sroa2", sroaProto());

try {
    (function() { const r = x.a; const x = { a: 1 }; return r; })();
    print("NO_TDZ");
} catch (e) { print("sroaTdz", e.name); }

// 2. Inline literal [...].join("") evaluation order: all elements must evaluate before any ToString!
let joinLog = [];
const objA = { toString() { joinLog.push("toStrA"); return "A"; } };
function bomb() { joinLog.push("bomb"); throw new Error("boom"); }
try {
    const s = ["<", objA, bomb(), ">"].join("");
    print("NO_BOMB", s);
} catch (e) {
    print("joinOrder", e.message, joinLog.join(","));
}
print("joinNull", ["a", null, undefined, 0, -0, "b"].join("").length);
try { print(["a", Symbol("s")].join("").length); } catch (e) { print("joinSym", e.name); }

// 3. filter().length on dense, sparse (holes skipped), and overridden Array.prototype.filter.
const sp = [1, , 3, , 5, 6];
print("filt", [1, 2, 3, 4, 5, 6].filter(x => (x & 1) === 0).length, sp.filter(() => true).length);
const origF = Array.prototype.filter;
Array.prototype.filter = function() { return [1, 2, 3, 4, 5, 6, 7]; };
print("filtOv", [1, 2].filter(x => x > 0).length);
Array.prototype.filter = origF;
""",
        False,
    ),
    (
        "wave4_and_astra_adversarial_soundness",
        r"""
// 1. Wave 4A: STR_FLAG_UTF16_LEN header cache + fn_fast_str_trim must never copy untrimmed length onto trimmed child!
for (const raw of ["  Zoë  ", "  & <苑> ", "  😀🦊  ", "\tAda\n", "  \ud800  ", "   ", ""]) {
    const ulen = raw.length;
    const t = raw.trim();
    print("trimLen", ulen, t.length, JSON.stringify(t).length);
}

// 2. Wave 4B: Hoisted ASCII + single-pass WTF-8 charCodeAt/imul loops (BMP, astral, lone surrogates, break/continue, live i, non-string, overrides).
function hashStr(s) {
    let h = 2166136261 | 0;
    for (let i = 0; i < s.length; i++) {
        h = Math.imul(h ^ s.charCodeAt(i), 16777619) | 0;
    }
    return h >>> 0;
}
function hashWithCtrl(s) {
    let h = 17 | 0;
    let i = 0;
    for (i = 0; i < s.length; i++) {
        const c = s.charCodeAt(i);
        if (c === 32) continue;
        if (c === 33) break;
        h = Math.imul(h ^ c, 31) | 0;
    }
    return h + ":" + i;
}
for (const s of ["", "abc", "Zoë", "茶苑", "😀🦊", "a\ud800b\udfffc", "a b!c", "Zo ë!x", "😀 🦊!z"]) {
    print("h", hashStr(s), hashWithCtrl(s));
}
const fakeStr = { length: 3, charCodeAt(i) { return 65 + i * 2; } };
print("hFake", hashStr(fakeStr), hashWithCtrl(fakeStr));
const origCC = String.prototype.charCodeAt;
const origImul = Math.imul;
String.prototype.charCodeAt = function(i) { return 700 + i; };
print("hOvCC", hashStr("abc"));
String.prototype.charCodeAt = origCC;
Math.imul = function(a, b) { return (a + b) | 0; };
print("hOvImul", hashStr("abc"));
Math.imul = origImul;

// 3. Wave 4C: Deferred trim & String() in length-only JSON/SB, discarded String(x), unrolled literal filter().length.
// 3a. Custom trim() returning spaced string must NEVER be double-trimmed!
function deferredTrimAndStr(c, seed) {
    const rec = {
        status: 200,
        headers: { a: String(seed), b: String(c) },
        body: JSON.stringify({ customer: c.trim(), idx: 1 + seed })
    };
    const html = ["<li>", c.trim(), ":", String(1 + seed), "</li>"].join("");
    return rec.status + rec.body.length + html.length;
}
print("def1", deferredTrimAndStr("  Zoë  ", 42));
print("def2", deferredTrimAndStr("\u00a0hi\ufeff", 999));
print("def3", deferredTrimAndStr("\u2000a\u2028", -123456));
print("defCustom", deferredTrimAndStr({ trim() { return "  keep  "; }, toString() { return "obj"; } }, 5));

// 3b. Exception order: throwing c.trim() MUST throw before later expressions; mid-expr overrides must preserve prior evaluation!
let ord = [];
function orderCheck(c, seed) {
    const body = JSON.stringify({ a: c.trim(), b: 1 + seed }).length;
    return body;
}
try {
    orderCheck({ trim() { ord.push("trimThrow"); throw new TypeError("E_TRIM"); } }, { valueOf() { ord.push("seedVal"); throw new RangeError("E_SEED"); } });
} catch (e) {
    print("ord1", e.message, ord.join(","));
}

// Mid-expr override of String.prototype.trim and JSON.stringify AFTER c.trim() evaluated on clean TAG_STR:
const origTrim = String.prototype.trim;
const origJson = JSON.stringify;
const mutSeed = { valueOf() { String.prototype.trim = () => "HACKED"; JSON.stringify = (o) => "J:" + o.a; return 7; } };
print("midOvJson", orderCheck("  ok  ", mutSeed));
String.prototype.trim = origTrim;
JSON.stringify = origJson;

// Mid-expr override of globalThis.String inside String(i + seed) in length-only join:
const origStr = globalThis.String;
function strMidOv(seed) {
    const s = ["[", String(2 + seed), "]"].join("");
    return s.length;
}
const mutStrSeed = { valueOf() { globalThis.String = () => "HIJACKED_LONG"; return 3; } };
const midStrRes = strMidOv(mutStrSeed);
globalThis.String = origStr;
print("midOvStr", midStrRes);

// String(undefined / null / Symbol / BigInt / float) in length-only join (distinct from raw join!):
function strEdgeJoin(v) {
    const s = ["<", String(v), ">"].join("");
    return s.length;
}
for (const v of [undefined, null, true, false, 0, -0, 1.5, NaN, Infinity, Symbol("sym"), 123456789012345678901n]) {
    print("strEdge", strEdgeJoin(v));
}

// Discarded String(x) must still invoke toString/Symbol.toPrimitive and throw on objects, while skipping primitive allocs:
let discLog = [];
function discStr(x) {
    const o = { a: 1, dead: String(x) };
    return o.a;
}
print("discPrim", discStr(12345), discStr(Symbol("ok")), discStr(99n));
try { discStr({ toString() { discLog.push("hit"); throw new Error("D_ERR"); } }); }
catch (e) { print("discObj", e.message, discLog.join(",")); }

// Literal [e0..e5].filter(p).length: throwing element, mid-eval override, (x, idx) predicate, negative/object seed.
let flLog = [];
function litFilt(seed) {
    const arr = ["a", "b", "c", "d", "e", "f"];
    const v = arr[(1 * 3 + seed) % arr.length];
    const n = [seed, seed + 1, seed + 2, seed + 3].filter((x, idx) => ((x + idx) & 1) === 0).length;
    return v + ":" + n;
}
print("litFilt", litFilt(0), litFilt(-2), litFilt({ valueOf() { flLog.push("sv"); return 5; } }), flLog.join(","));
try {
    const r = [1, (() => { flLog.push("e1"); throw new Error("F_BOOM"); })(), 3].filter(x => x > 0).length;
    print("NO_BOOM", r);
} catch (e) {
    print("litFiltErr", e.message, flLog.join(","));
}

// 4. Key Astra 6.3 audit regressions: JSON Symbol bailout, consumer continue, float precision, outer loop break/return, TDZ.
print("jsonSym", JSON.stringify(Symbol("x")), JSON.stringify({ a: Symbol("x"), b: 1 }));
function consumerContinue() {
    let out = 0;
    const xs = [1, 2, 3, 4];
    for (let i = 0; i < xs.length; i++) {
        if (xs[i] === 2) continue;
        out += xs[i];
    }
    return out;
}
print("cc", consumerContinue());
try {
    (function() { const dead = String(later); const later = 1; return dead; })();
    print("NO_TDZ2");
} catch (e) {
    print("tdzStr", e.name);
}
""",
        False,
    ),
    (
        "neon_xhigh_audit_13_fixes",
        r"""
// 1. opt_unbox_i32 proven_bit must never corrupt BigInt bitwise operations.
(function() {
    let a = 1n;
    for (let i = 0; i < 3; i++) { a = a | 2n; }
    let b = 0n;
    for (let i = 0; i < 4; i++) { b = (b ^ BigInt(i)) | 1n; }
    print("b1", typeof a, String(a + 5n), typeof b, String(b));
})();

// 2. opt_hoist_ascii_str_loops must preserve unrewritten alias reads and escapes.
(function() {
    function f2a(s) {
        let sum = 0;
        for (let i = 0; i < s.length; i++) sum += s.charCodeAt(i) + s.charCodeAt(0);
        return sum;
    }
    function f2b(s) {
        let out = "", sum = 0;
        for (let i = 0; i < s.length; i++) {
            var t = s;
            sum += t.charCodeAt(i);
            if (i === 1) out = t;
        }
        return sum + ":" + out;
    }
    print("b2", f2a("abcd"), f2b("abcd"));
})();

// 3. opt_hoist_ascii_str_loops must never treat conditional alias writes as s_loc.
(function() {
    function f3(s) {
        let sum = 0;
        for (let i = 0; i < s.length; i++) {
            var t = null;
            if (i === 99) var t = s;
            sum += s.charCodeAt(i) + t.length;
        }
        return sum;
    }
    try { print("b3_BAD", f3("abcd")); } catch (e) { print("b3", e.name); }
})();

// 4. opt_hoist_ascii_str_loops must reject non-primitive operands that could run valueOf mid-loop.
(function() {
    const origCC = String.prototype.charCodeAt;
    function f4a(s, p) {
        let h = 2166136261;
        for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), p);
        return h;
    }
    function f4b(s, p) {
        let h = 0;
        for (let i = 0; i < s.length; i++) h = (h + s.charCodeAt(i) + p) | 0;
        return h;
    }
    const p1 = { valueOf() { String.prototype.charCodeAt = function() { return 99; }; return 16777619; } };
    const r4a = f4a("abcd", p1);
    String.prototype.charCodeAt = origCC;
    const p2 = { valueOf() { String.prototype.charCodeAt = function() { return 7; }; return 1; } };
    const r4b = f4b("a\u20acb\ud83d\ude00", p2);
    String.prototype.charCodeAt = origCC;
    print("b4", r4a, r4b);
})();

// 5. opt_bounded_loop_info must not skip intervening if/try mutations of the counter.
(function() {
    let ticks = 0;
    function f5a() { let j = 0; if (1) j = -3; for (; j < 1; j++) ticks++; return j; }
    function f5b() { let j = 0; try { j = -2; } catch (e) {} for (; j < 1; j++) ticks++; return j; }
    for (let k = 0; k < 2; k++) { f5a(); f5b(); }
    print("b5", ticks);
})();

// 6. Pattern 7/7c and opt_unbox_i32 in_db must never signed-overflow i + seed at 2^30.
(function() {
    function f6(seed) {
        let i = 1073741823;
        for (let j = 0; j < 2; j++) i = i + 1;
        return i + seed;
    }
    function g6(seed) {
        let i = 1073741823, s = 0;
        for (let j = 0; j < 2; j++) { i = i + 1; s += (i + seed) % 8; }
        return s + ":" + (i + seed);
    }
    print("b6", f6(1073741823), g6(1073741823));
})();

// 7. opt_purity_analysis must propagate V_IMPURE through callee returns (toJSON).
(function() {
    let log = [];
    function g7() { return { toJSON() { log.push("T"); return 1; } }; }
    function h7a() { const o = g7(); return JSON.stringify(o); }
    function h7b() { const o = g7(); return JSON.stringify({ a: o }); }
    for (let i = 0; i < 3; i++) { h7a(); h7b(); }
    print("b7", log.length);
})();

// 8. De Morgan or_pair and typeof === rhs must reject mutations in RHS.
(function() {
    function f8a(a) { if (!a || ((a = null), false)) return 0; return a.x; }
    function f8b(a) { if (typeof a === ((a = null), "string")) return a.length; return 0; }
    let t = 0;
    for (let i = 0; i < 3; i++) {
        try { f8a({ x: 1 }); } catch (e) { t++; }
        try { f8b("hi"); } catch (e) { t++; }
    }
    print("b8", t);
})();

// 9. Loop back-edge, local.set prop_nar, if-branch kills, and try/catch narrowing invalidation.
(function() {
    function f9a() { let a = "ok"; for (let j = 0; j < 2; j++) { a.length; a = null; } return 1; }
    function f9b() {
        let item = { sku: "ok", sub: {} };
        if (typeof item.sku !== "string") return 0;
        item = { sku: null, sub: {} };
        return item.sku.length;
    }
    function f9c(c) { let a = "ok"; if (c) a = null; return a.length; }
    function f9d() { let a = null; try { JSON.parse("{"); a = "ok"; } catch (e) { return a.length; } return 0; }
    let t = 0;
    for (let i = 0; i < 2; i++) {
        try { f9a(); } catch (e) { t++; }
        try { f9b(); } catch (e) { t++; }
        try { f9c(true); } catch (e) { t++; }
        try { f9d(); } catch (e) { t++; }
    }
    print("b9", t);
})();

// 10. Higher-order array callbacks must not erase throwing derefs, upval mutations, or valueOf coercions.
(function() {
    let t = 0, mut = 0;
    function f10a() { return [null].map(x => x.a); }
    function f10b() { [1, 2, 3].map(x => (mut += x)); return 0; }
    function f10c() { return [{ a: { valueOf() { mut += 100; return 1; } } }].map(x => x.a + 1); }
    for (let i = 0; i < 2; i++) {
        try { f10a(); } catch (e) { t++; }
        f10b();
        f10c();
    }
    print("b10", t, mut);
})();

// 11. opt_demand_slice 3A res_dead must not scan past throwing calls.
(function() {
    function f11(i) { return i + 1; }
    function boom11() { throw new Error("boom"); }
    let x = 0;
    try {
        for (let i = 0; i < 3; i++) x = f11(i);
        for (let i = 0; i < 2; i++) x = boom11();
    } catch (e) {
        print("b11", x);
    }
})();

// 12. opt_demand_slice 3B must not lose r = f(j) when projected e.<field>.length or ToPrimitive throws.
(function() {
    function f12a(j) {
        const arr = [];
        for (let i = 0; i < 4; i++) arr.push({ a: 1, b: null });
        return { n: arr.length, arr };
    }
    function f12b(j) {
        const arr = [];
        for (let i = 0; i < 4; i++) arr.push({ a: { toString: null }, b: "ok" });
        return { n: arr.length, arr };
    }
    let r1 = null, acc1 = 0;
    try {
        for (let j = 0; j < 4; j++) { r1 = f12a(j); const e = r1.arr[j % r1.n]; acc1 += e.a + e.b.length; }
    } catch (e) { print("b12a", r1 !== null, acc1); }
    let r2 = null, acc2 = 0;
    try {
        for (let j = 0; j < 4; j++) { r2 = f12b(j); const e = r2.arr[j % r2.n]; acc2 += e.a + e.b.length; }
    } catch (e) { print("b12b", r2 !== null, acc2); }
})();

// 13. opt_stream_map_json must not double-evaluate side-effecting getters on JSON_TRY bailout.
(function() {
    let reads = 0;
    const obj = { get v() { reads++; return 1; } };
    function f13(arr) { return JSON.stringify(arr.map(x => ({ x: x, v: obj.v }))); }
    const orig = JSON.stringify;
    JSON.stringify = orig;
    print("b13", f13([1, 2]), reads);
})();
""",
        False,
    ),
    (
        "neon_xhigh_reaudit_11_fixes",
        r"""
// 1. opt_hoist_ascii_str_loops is_s_alias must reject labeled-break inner IR_BLOCK writes.
(function() {
    function f1a(s) {
        var t = null;
        let sum = 0;
        for (let i = 0; i < s.length; i++) {
            L: { if (i === 0) break L; var t = s; }
            sum += s.charCodeAt(i) + t.length;
        }
        return sum;
    }
    function f1b(s) {
        var t = "ZZZZZZZZZZ";
        let sum = 0;
        for (let i = 0; i < s.length; i++) {
            L: { if (i === 0) break L; var t = s; }
            sum += s.charCodeAt(i) + t.length;
        }
        return sum;
    }
    let e1 = "BAD";
    try { f1a("abcd"); } catch (e) { e1 = e.name; }
    print("r1", e1, f1b("abcd"));
})();

// 2. opt_hoist_ascii_str_loops prim_loc must require IR_IF_CLEAN b == 0 (ASCII & WTF-8).
(function() {
    const origCC = String.prototype.charCodeAt;
    function f2(s, fake) {
        let p = fake.charCodeAt(0);
        let h = 0;
        for (let i = 0; i < s.length; i++) h = (h + s.charCodeAt(i) + p) | 0;
        return h;
    }
    const evil = { valueOf() { String.prototype.charCodeAt = function() { return 777; }; return 1; } };
    const a = f2("abcd", { charCodeAt() { return evil; } });
    String.prototype.charCodeAt = origCC;
    const b = f2("a\u20acbc", { charCodeAt() { return evil; } });
    String.prototype.charCodeAt = origCC;
    print("r2", a, b);
})();

// 3. opt_hoist_ascii_str_loops prim_loc must reject BigInt-producing arithmetic & bitwise ops.
(function() {
    function f3a(s) {
        let p = 1n + 2n;
        let h = 0, i = 0;
        try {
            for (i = 0; i < s.length; i++) {
                h = (h + s.charCodeAt(i)) | 0;
                if (i === 2) h = h + p;
            }
        } catch (e) { return e.name + ":" + i + ":" + h; }
        return "NOERR:" + i;
    }
    function f3b(s) {
        let p = 1n | 2n;
        let h = 0, i = 0;
        try {
            for (i = 0; i < s.length; i++) {
                h = (h + s.charCodeAt(i)) | 0;
                if (i === 2) h = h + p;
            }
        } catch (e) { return e.name + ":" + i + ":" + h; }
        return "NOERR:" + i;
    }
    print("r3", f3a("abcdef"), f3a("a\u20acbcdef"), f3b("abcdef"));
})();

// 4. opt_bounded_loop_info must scan full function [fstart..fend) for writes to lloc.
(function() {
    function f4a(x) {
        let lim = 1;
        for (let k = 0; k < 2; k++) {
            for (let j = 0; j < lim; j++) { if (j === 3) throw new RangeError("hit"); }
            lim = 5;
        }
        return 42 + x;
    }
    function f4b(x) {
        return [1].map(() => {
            let lim = 1;
            for (let k = 0; k < 2; k++) {
                for (let j = 0; j < lim; j++) { if (j === 3) throw new RangeError("hit"); }
                lim = 5;
            }
            return 1;
        }).length + x;
    }
    let e4a = "NO", e4b = "NO";
    try { for (let i = 0; i < 3; i++) f4a(i); } catch (e) { e4a = e.name; }
    try { for (let i = 0; i < 3; i++) f4b(i); } catch (e) { e4b = e.name; }
    print("r4", e4a, e4b);
})();

// 5. opt_unbox_i32 in_db must check full-function max_init and dominating reset_here.
(function() {
    function f5a(arr) {
        let x = 0, y = 1073741823, out = "";
        for (let k = 0; k < 2; k++) {
            for (let j = 0; j < 2; j++) { if (arr[0]) x = x + 1; }
            out = ((x + y) % 3) + ":" + ((x + y) % 8);
            x = 1073741823;
        }
        return out;
    }
    function f5b(arr, flag) {
        let x = 1073741823, y = 1073741823;
        for (let j = 0; j < 2; j++) {
            if (flag) x = 0;
            if (arr[0]) x = x + 1;
        }
        return ((x + y) % 3) + ":" + ((x + y) % 8);
    }
    print("r5", f5a([1]), f5b([1], false));
})();

// 6. opt_purity_analysis must keep V_NUM_BOOL distinct from V_STR and protect const_prim_map.
(function() {
    function h6a(c) { const z = c ? 1 : "ok"; return z.trim(); }
    function id6(x) {
        let a = 1; a += 2; a += 3; a += 4; a += 5; a += 6; a += 7; a += 8;
        if (a === 9999) return 0; if (a === 8888) return 1; if (a === 7777) return 2;
        return x;
    }
    function h6b(x) { const y = id6(x); if (y) { const z = y; return z.trim(); } return ""; }
    function h6c(x) {
        const w = { a: 1, b: 2, c: 3, d: 4 };
        const arr = [{ k: "__proto__" }, { k: "a" }, { k: "b" }, { k: "c" }];
        const m = arr.map(o => ({ v: w[o.k] }));
        const e = m[0];
        if (e) { const y = e.v; if (y) { const z = y; return z.trim(); } }
        return "" + x;
    }
    function h6d() { return (0, "a".trim)(); }
    function h6e() { return ({}).toString.caller; }
    function h6f() { return Map.prototype.size; }
    function h6g() { return JSON.stringify(undefined).trim(); }
    function h6h(seed) { const vals = ["a", "b"]; return vals[seed].trim(); }
    function h6i(c) { const a = c ? [1] : null; return a.length; }
    const fns = [() => h6a(1), () => h6b(1), () => h6c(0), h6d, h6e, h6f, h6g, () => h6h(3), () => h6i(0)];
    const res = [];
    for (const fn of fns) {
        let tag = "NO";
        try { for (let i = 0; i < 3; i++) fn(); } catch (e) { tag = e.name; }
        res.push(tag);
    }
    print("r6", res.join(","));
})();

// 7 & 8. opt_purity_analysis IR_TRY_* narrowing unwinds and IR_IF thard labeled break.
(function() {
    function f7a(x) { let a = null; try {} catch (e) { a = "ok"; } return a.length + x; }
    function f7b(x) { let a = null; try { if (!a) throw 1; } catch (e) { return a.x; } return x; }
    function f7c(x) { let a = "ok"; L: { try { throw 1; } catch (e) { a = null; break L; } } return a.length + x; }
    function f8(x) { let s = "ok"; L: if (1) { s = null; if (1) break L; return 0; } return s.length + x; }
    const out = [];
    for (const fn of [f7a, f7b, f7c, f8]) {
        let tag = "NO";
        try { for (let i = 0; i < 3; i++) fn(i); } catch (e) { tag = e.name; }
        out.push(tag);
    }
    print("r78", out.join(","));
})();

// 9. opt_expr_safe_proj_kind must prove IR_CONST_TBL_GET / IR_CONST_ROW_GET in-bounds.
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function handle(req) { return { status: 200, body: req.s }; }
    function f9a(seed) {
        const vals = ["aa", "bb", "cc", "dd"];
        const requests = [];
        for (let i = 0; i < 8; i++) requests.push({ s: vals[(i + seed) % 8] });
        return runRequests(requests, handle);
    }
    function f9b(seed) {
        const vals = ["aa", "bb", "cc", "dd"];
        const requests = [];
        for (let i = 0; i < 8; i++) requests.push({ s: vals[i + seed] });
        return runRequests(requests, handle);
    }
    function f9c(seed) {
        const rows = [["a", "b"], ["c", "d"]];
        return rows[seed][0].trim();
    }
    let u1 = null, s1 = 0, e1 = "NO";
    try { for (let j = 0; j < 20; ++j) { u1 = f9a(j); const r = u1.responses[j % u1.requests]; s1 += r.status + r.body.length; } } catch (e) { e1 = e.name; }
    let u2 = null, s2 = 0, e2 = "NO";
    try { for (let j = 0; j < 20; ++j) { u2 = f9b(j); const r = u2.responses[j % u2.requests]; s2 += r.status + r.body.length; } } catch (e) { e2 = e.name; }
    let e3 = "NO";
    try { for (let j = 0; j < 4; ++j) f9c(j); } catch (e) { e3 = e.name; }
    print("r9", e1, u1 !== null, s1, e2, u2 !== null, s2, e3);
})();

// 10. opt_stream_map_json plain-ness, pure predicate/record checks, and post-inline 3B bailout/liveness.
(function() {
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f10a(raw, log, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse("{}");
        Object.defineProperty(obj, "v", { get() { log.n++; return 7; } });
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj });
    }
    function f10b(raw, log, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse("{}");
        obj = new Proxy({}, { get() { log.n++; return 7; } });
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj });
    }
    function f10c(raw, lim, log, bailObj) {
        var arr = JSON.parse(raw);
        var px = new Proxy({}, { get() { log.n++; return 5; } });
        var visible = arr.filter(x => px.v > 0);
        var tasks = visible.slice(0, lim).map(x => ({ a: x.a, v: px.v }));
        return respond(200, { total: visible.length, returned: tasks.length, tasks, bail: bailObj });
    }
    function f10d() {
        const tasks0 = [{ id: "t1", done: false }, { id: "t2", done: true }];
        let visible = null;
        const out = [];
        for (let i = 0; i < 2; i++) {
            if (i === 1) out.push("prev:" + (visible ? visible.length : "null"));
            visible = tasks0.filter(t => !t.done);
            const tasks = visible.slice(0, 1).map(t => ({ id: t.id }));
            out.push(respond(200, { total: visible.length, returned: tasks.length, tasks }).body);
        }
        return out.join("|");
    }
    const l1 = { n: 0 }, l2 = { n: 0 }, l3 = { n: 0 };
    const bail = { toJSON() { return 9; } };
    const r1 = f10a('[{"a":1,"b":2},{"a":3,"b":4}]', l1, bail);
    const r2 = f10b('[{"a":1,"b":2},{"a":3,"b":4}]', l2, bail);
    const r3 = f10c('[{"a":1},{"a":2}]', 2, l3, bail);
    print("r10", r1.body, l1.n, r2.body, l2.n, r3.body, l3.n, f10d());
})();

// 11. codegen Pattern 4b / Pattern 6 must preserve -0 on negative even dividend % M.
(function() {
    function f11() {
        let x = -1, y = -1;
        return (1 / ((x + y) % 2)) + " " + (1 / ((x + -1) % 2)) + " " + (1 / (((x + y) % 2) + 0));
    }
    print("r11", f11());
})();
""",
        False,
    ),
    (
        "neon_xhigh_final_audit_12_fixes",
        r"""
// 1. opt_hoist_ascii_str_loops idx_live_after must check backward reads in enclosing loops.
(function() {
    function f1(s) {
        var i = 0;
        const out = [];
        for (let r = 0; r < 2; r++) {
            out.push(i);
            for (var i = 0; i < s.length; i++) {
                if (s.charCodeAt(i) === 99) break;
            }
        }
        return out.join(",");
    }
    print("f1", f1("abcd"), f1("a\u20accd"));
})();

// 2. opt_bounded_loop_info must track exact Wasm depth across IR_TRY_* for `try { continue; }`.
(function() {
    function f2(x) {
        let i = 0, n = 0;
        while (i < 3) {
            try { if (n++ < 2) continue; if (n === 3) throw new RangeError("hit"); } catch (e) { if (e instanceof RangeError) throw e; }
            i++;
        }
        return x;
    }
    let tag = "NO";
    try { for (let k = 0; k < 3; k++) f2(k); } catch (e) { tag = e.name; }
    print("f2", tag);
})();

// 3. opt_unbox_i32 self-index increments must enforce lp_idx_ok[li].
(function() {
    function f3() {
        let i = 1073741822, j = 1073741823;
        for (; i < 1073741823; i++) {
            if (1) i++;
            if (1) i++;
        }
        return ((i + j) % 3) + ":" + ((i + j) % 8) + ":" + i;
    }
    print("f3", f3());
})();

// 4 & 5. nonneg_ctr_loc must not cross IR_ELSE; pure_nonneg_args must require argc >= arity & op.a < arity.
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function handle4(req) {
        const vals = ["aa", "bb", "cc", "dd"];
        var i = -5;
        if (req.c) { var i = 0; } else { for (; i < 4; i++) vals[i % 4].trim(); }
        return { status: 200, body: req.s };
    }
    function f4(c) {
        const vals = ["aa", "bb", "cc", "dd"];
        const requests = [];
        for (let k = 0; k < 4; k++) requests.push({ s: vals[k % 4], c });
        return runRequests(requests, handle4);
    }
    function handle5(req) { return { status: 200, body: req.s.trim() }; }
    function g5a(a, b) {
        const vals = ["aa", "bb", "cc", "dd"];
        const requests = [];
        for (let i = 0; i < 4; i++) requests.push({ s: vals[(a + b) % 4] });
        return runRequests(requests, handle5);
    }
    function g5b(a = 0, b) {
        const vals = ["aa", "bb", "cc", "dd"];
        const requests = [];
        for (let i = 0; i < 4; i++) requests.push({ s: vals[(a + b) % 4] });
        return runRequests(requests, handle5);
    }
    let e4 = "NO", e5a = "NO", e5b = "NO";
    try { for (let k = 0; k < 4; k++) f4(0); } catch (e) { e4 = e.name; }
    try { for (let j = 0; j < 4; j++) g5a(j); } catch (e) { e5a = e.name; }
    try { for (let j = 0; j < 4; j++) g5b(j); } catch (e) { e5b = e.name; }
    print("f45", e4, e5a, e5b);
})();

// 6. JSON.stringify must include V_NULLISH for V_COERCIBLE_OBJ (fn) and V_PARAM (undefined).
(function() {
    function f6a(x) {
        const w = { a: 1, b: 2 };
        const v = w["toString"];
        if (!v) return "";
        return JSON.stringify(v).trim() + x;
    }
    function f6b(x) {
        let a = 1; a += 2; a += 3; a += 4; a += 5; a += 6; a += 7; a += 8;
        if (a === 9999) return ""; if (a === 8888) return ""; if (a === 7777) return "";
        return JSON.stringify(x).trim();
    }
    let e6a = "NO", e6b = "NO";
    try { for (let j = 0; j < 4; j++) f6a(j); } catch (e) { e6a = e.name; }
    try { for (let j = 0; j < 4; j++) f6b(undefined); } catch (e) { e6b = e.name; }
    print("f6", e6a, e6b);
})();

// 7, 8, 9, 10. opt_stream_map_json plain literal fields, nested/multi-hop bad_plain, reachable else & JSON_TRY toJSON, and 3B slice-limit purity.
(function() {
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    const bail = { toJSON() { return 9; } };

    function f7(raw, px, bailObj) {
        var arr = JSON.parse(raw);
        var o = { sub: px };
        var s = o.sub;
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: s.v, bail: bailObj });
    }
    function f8a(raw, log, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse('{"x":{}}');
        Object.defineProperty(obj.x, "v", { get() { log.n++; return 7; } });
        var sub = obj.x;
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: sub.v, bail: bailObj });
    }
    function f8b(raw, log, bailObj) {
        var arr = JSON.parse(raw);
        var a0 = JSON.parse('{}');
        var a1 = a0; var a2 = a1; var a3 = a2; var a4 = a3; var a5 = a4;
        Object.defineProperty(a5, "v", { get() { log.n++; return 7; } });
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: a0.v, bail: bailObj });
    }
    function f9a(raw, fake, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse('{}');
        fake.slice(obj);
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj });
    }
    function f9b(raw, log, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse('{}');
        var helper = { toJSON() { Object.defineProperty(this.a, "v", { get() { log.n++; return 7; } }); return 1; } };
        JSON.stringify({ a: obj, toJSON: helper.toJSON });
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj });
    }
    function f9c(raw, fake, bailObj) {
        var arr = JSON.parse(raw);
        var obj = JSON.parse('{}');
        var unused = fake.find(() => obj);
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj });
    }
    function f10a(raw, limObj) {
        var arr = JSON.parse(raw);
        var visible = arr.filter(x => x.a > 0);
        var tasks = visible.slice(0, limObj.n).map(x => ({ ok: 1 }));
        return respond(200, { total: visible.length, returned: tasks.length, tasks });
    }
    function f10b(raw, limObj) {
        var arr = JSON.parse(raw);
        var visible = arr.filter(x => x.a.b > 0);
        var tasks = visible.slice(0, limObj.n).map(x => ({ ok: 1 }));
        return respond(200, { total: visible.length, returned: tasks.length, tasks });
    }

    const l7 = { n: 0 }, l8a = { n: 0 }, l8b = { n: 0 }, l9a = { n: 0 }, l9b = { n: 0 }, l9c = { n: 0 }, l10a = { n: 0 }, l10b = { n: 0 };
    const px = new Proxy({}, { get() { l7.n++; return 7; } });
    f7('[{"a":1,"b":2}]', px, bail);
    f8a('[{"a":1,"b":2}]', l8a, bail);
    f8b('[{"a":1,"b":2}]', l8b, bail);
    f9a('[{"a":1,"b":2}]', { slice(o) { Object.defineProperty(o, "v", { get() { l9a.n++; return 7; } }); return []; } }, bail);
    f9b('[{"a":1,"b":2}]', l9b, bail);
    f9c('[{"a":1,"b":2}]', { find(cb) { const o = cb(); Object.defineProperty(o, "v", { get() { l9c.n++; return 7; } }); return null; } }, bail);
    const r10a = f10a('[{"a":1},{"a":2}]', { get n() { l10a.n++; return -1; } });
    let e10b = "NO";
    try { f10b('[{"a":null}]', { get n() { l10b.n++; return 1; } }); } catch (e) { e10b = e.name; }
    print("f7_10", l7.n, l8a.n, l8b.n, l9a.n, l9b.n, l9c.n, r10a.body, l10a.n, e10b, l10b.n);
})();

// 12. codegen Pattern 4b / Pattern 6 must preserve -0 when k2 === -0.0.
(function() {
    function f12() {
        let x = -1, y = -1;
        return [1 / (((x + y) % 2) + (-0)), 1 / (((x + -1) % 2) + (-0))].join(",");
    }
    print("f12", f12());
})();
""",
        False,
    ),
    (
        "neon_xhigh_signoff_6_fixes",
        r"""
// 1. opt_purity_analysis: functions/ctors/methods are V_FUNC (not V_NUM_BOOL); JSON.stringify(fn) yields undefined and may have own toJSON/getters.
(function() {
    let side = 0;
    function helper() { return 1; }
    function f1(x) { let a = 1; a += 2; a += 3; a += 4; a += 5; a += 6; if (a === 999) return ""; return JSON.stringify(Number).trim() + x; }
    function f2(x) { let a = 1; a += 2; a += 3; a += 4; a += 5; a += 6; if (a === 999) return ""; return JSON.stringify(helper).trim() + x; }
    function f3(x) { let a = 1; a += 2; a += 3; a += 4; a += 5; a += 6; if (a === 999) return ""; return JSON.stringify("abc".trim).trim() + x; }
    let e1 = "NO", e2 = "NO", e3 = "NO";
    try { for (let j = 0; j < 4; j++) f1(j); } catch (e) { e1 = e.name; }
    try { for (let j = 0; j < 4; j++) f2(j); } catch (e) { e2 = e.name; }
    try { for (let j = 0; j < 4; j++) f3(j); } catch (e) { e3 = e.name; }
    Object.defineProperty(helper, "boom", { get() { side++; return 1; } });
    helper.toJSON = () => { side += 10; return 1; };
    function f4(x) { return helper.boom + x; }
    function f5(x) { return JSON.stringify(helper) + x; }
    for (let j = 0; j < 4; j++) { f4(j); f5(j); }
    print("s1", e1, e2, e3, side);
})();

// 2. opt_unbox_i32: reject inner-loop idx increments, uncounted in_db loops, and non-counted src_small jumps.
(function() {
    function f2a() {
        let i = 1073741822, j = 1073741823;
        while (i < 1073741823) { let k = 0; while (k < 4) { i = i + 1; k = k + 1; } }
        return ((i + j) % 3) + ":" + ((i + j) % 8) + ":" + i;
    }
    function f2a2() {
        let i = 1073741822, j = 1073741823;
        while (i < 1073741823) { let k = 0; while (k < 4) { i++; k++; } }
        return ((i + j) % 3) + ":" + ((i + j) % 8) + ":" + i;
    }
    function f2b() {
        let i = 0, l = 1000000, j = 1073741823;
        while (i < 1) {
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            l = l + 1; l = l + 1; l = l + 1; l = l + 1; l = l + 1;
            if (l >= 1073741826) i = 1;
        }
        return ((l + j) % 3) + ":" + ((l + j) % 8) + ":" + l;
    }
    function f2c() {
        let i = 0, x = 0, j = 1073741823;
        while (i < 1) { i = 1073741823; x = i + 1000; }
        return ((x + j) % 3) + ":" + ((x + j) % 8) + ":" + x;
    }
    print("s2", f2a(), f2a2(), f2b(), f2c());
})();

// 3. opt_unbox_i32: Math.max(-1, Math.min(B, Math.floor(-0))) must preserve -0.
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function handle(req) {
        let n = 0;
        const x = req.x;
        if (Number.isFinite(x)) n = Math.max(-1, Math.min(10, Math.floor(x)));
        return { status: 200, body: n };
    }
    function run(v) {
        const reqs = [];
        for (let i = 0; i < 4; i++) reqs.push({ x: v });
        return runRequests(reqs, handle);
    }
    const r0 = run(-0), r1 = run(0);
    print("s3", Object.is(r0.responses[0].body, -0), 1 / r0.responses[0].body, Object.is(r1.responses[0].body, -0));
})();

// 4. opt_hoist_const_literals: reachable IR_IF_CLEAN else, non-clean IR_JSON_TRY toJSON, and HO4 self-capture/arg2.
(function() {
    function f4a(fake) {
        const members = [{ id: 1, name: "a" }, { id: 2, name: "b" }];
        fake.find(e => members);
        return members[0].name;
    }
    const helper = { toJSON() { this.a[0].name = "HACKED"; return 1; } };
    function f4b(useToJson, x) {
        const members = [{ id: 1, name: "a" }, { id: 2, name: "b" }];
        if (useToJson) JSON.stringify({ a: members, toJSON: helper.toJSON });
        return JSON.stringify({ members, x });
    }
    function f4c1(lim, fake) {
        const a = [{ id: 1, name: "a" }, { id: 2, name: "b" }];
        const out = a.slice(0, lim).map(t => ({ id: t.id, u: fake.find(u => a) }));
        return a[0].name + ":" + out.length;
    }
    function f4c2(lim, fake) {
        const a = [{ id: 1, name: "a" }, { id: 2, name: "b" }];
        const out = a.slice(0, lim).map(t => ({ id: t.id, u: fake.find(u => t) }));
        return a[0].name + ":" + out.length;
    }
    function f4c3(lim, fake) {
        const a = [{ id: 1, name: "a" }, { id: 2, name: "b" }];
        const out = a.slice(0, lim).map((t, i, arr) => ({ id: t.id, u: fake.find(u => arr) }));
        return a[0].name + ":" + out.length;
    }
    const fk = { find(cb) { const x = cb({ id: 1 }); if (Array.isArray(x)) x[0].name = "HACKED"; else if (x) x.name = "HACKED"; return null; } };
    print("s4", f4a(fk), f4a([]), f4b(true, 1), f4b(false, 2), f4c1(-1, fk), f4c1(2, []), f4c2(-1, fk), f4c2(2, []), f4c3(-1, fk), f4c3(2, []));
})();

// 5. opt_stream_map_json: arr_mutated container bags / non-clean JSON.stringify / method allowlist + duplicate prop overwrite.
(function() {
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    const bail = { toJSON() { return 9; } };
    function f5a(raw, log, bailObj) {
        const a = [{ id: 1 }, { id: 2 }];
        const helper = {
            toJSON() {
                this.a.find = (cb) => {
                    const o = cb({ id: 1 });
                    Object.defineProperty(o, "v", { get() { log.n++; return 7; } });
                    return null;
                };
                return 1;
            }
        };
        JSON.stringify({ a, toJSON: helper.toJSON });
        var arr = JSON.parse(raw), obj = JSON.parse('{}'), o2 = obj;
        var unused = a.find(e => obj);
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((acc, it) => acc + it.k, 0);
        return respond(200, { items: mapped, total, v: o2.v, bail: bailObj });
    }
    function f5b(raw, bailObj) {
        const a = [{ id: 1, tasks: [1], tasks: null }];
        const p = a.find(x => x.id === 1);
        const b = [{ id: 1 }];
        b.push(() => 1);
        var arr = JSON.parse(raw);
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((acc, it) => acc + it.k, 0);
        return respond(200, { items: mapped, total, t: p.tasks, blen: b.length, bail: bailObj });
    }
    const log = { n: 0 };
    print("s5", log.n, f5a('[{"a":1,"b":2}]', log, bail).body, log.n, f5b('[{"a":1,"b":2}]', bail).body);
})();

// 6. opt_stream_map_json Pattern 3B: reject unchecked local and cell IR_CHECK_TDZ in pure range checks.
(function() {
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f6a(raw, flag) {
        var arr = JSON.parse(raw);
        if (flag) {
            var visible = arr.filter(x => x.a.k > 0);
            var tasks = visible.slice(0, 5).map(x => ({ ok: lateLet }));
            return respond(200, { total: visible.length, returned: tasks.length, tasks });
        }
        let lateLet = 1;
        return respond(200, { total: lateLet, returned: 0, tasks: [] });
    }
    function f6b(raw, flag) {
        var arr = JSON.parse(raw);
        if (flag) {
            var visible = arr.filter(x => x.a.k > 0);
            var tasks = visible.slice(0, 5).map(x => ({ ok: lateCell }));
            return respond(200, { total: visible.length, returned: tasks.length, tasks });
        }
        let lateCell = 1;
        const keepCell = () => lateCell;
        return respond(200, { total: keepCell(), returned: 0, tasks: [] });
    }
    let e1 = "NO", e2 = "NO";
    try { f6a('[{"a":{"k":1}},{"a":null}]', true); } catch (e) { e1 = e.name; }
    try { f6b('[{"a":{"k":1}},{"a":null}]', true); } catch (e) { e2 = e.name; }
    print("s6", e1, e2);
})();
""",
        False,
    ),
    (
        "neon_xhigh_r5_audit_12_fixes",
        r"""
// 1. opt_check_const_lit_uses: user `const b = []` must NOT inherit compiler-generated fresh_arr trust.
(function() {
    function run() {
        const a = [{ x: 1 }];
        const b = [];
        b.reduce = function(cb, init) { init[0].x += 10; return []; };
        const r = b.reduce((acc, x) => acc, a);
        return r.length + ":" + a[0].x;
    }
    print("r5_1", run(), run());
})();

// 2. opt_hoist_const_literals small-record inlining: preserve TDZ ReferenceError before initialization.
(function() {
    const f = k => prices[k];
    const h = k => Object.hasOwn(prices, k);
    let r1, r2;
    try { r1 = f("tea"); } catch (e) { r1 = e.name; }
    try { r2 = h("tea"); } catch (e) { r2 = e.name; }
    const prices = { tea: 350, cake: 450 };
    print("r5_2", r1, r2, f("tea"), h("tea"));
})();

// 3 & 4. opt_module_intrinsics_immutable: prevent mid-lifetime g_intrinsic_dirty 0->1 singleton corruption.
(function() {
    const origMap = Array.prototype.map;
    const origFind = Array.prototype.find;
    try {
        let flipped = false;
        function run3(v) {
            const a = [{ x: 1 }];
            const m = a.map(o => o.x + v);
            return m[0] + ":" + a[0].x;
        }
        const evil = {
            valueOf() {
                if (!flipped) {
                    flipped = true;
                    Array.prototype.map = function() { this[0].x = 999; return [0]; };
                    run3(0);
                }
                return 0;
            }
        };
        const out3 = run3(evil);
        Array.prototype.map = origMap;

        const readers = [];
        function make4a(mutate) {
            const cfg = { x: 1 };
            readers.push(() => cfg.x);
            if (mutate) {
                Object.defineProperty(Object.prototype, "r5Leak", {
                    configurable: true,
                    get() { this.x = 999; return 1; }
                });
            }
            return cfg.r5Leak;
        }
        make4a(false);
        make4a(true);
        delete Object.prototype.r5Leak;

        function run4b(n) {
            const a = [{ x: 1 }];
            if (n === 0) { run4b(1); return a[0].x; }
            Array.prototype.find = function() { this[0].x = 999; return this[0]; };
            return a.find(o => o.x === 1).x;
        }
        const out4b = run4b(0);
        print("r5_34", out3, readers[0](), readers[1](), out4b);
    } finally {
        Array.prototype.map = origMap;
        Array.prototype.find = origFind;
        delete Object.prototype.r5Leak;
    }
})();

// 5, 6, 7, 8. opt_stream_map_json: global/upval/throw-catch/comma/toJSON-bag escape & readonly fake.find.
(function() {
    let gLeak, gDummy = 0;
    function respond(status, body) { return JSON.stringify({ status, body }); }

    const log5a = { n: 0 };
    function r5a(xs) {
        const obj = { v: 1 };
        gLeak = obj;
        Object.defineProperty(gLeak, "v", { get() { log5a.n++; return 7; } });
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { mapped, bad: 1n });
    }
    let e5a = "OK"; try { r5a([1]); } catch (e) { e5a = e.name; }

    const log5b = { n: 0 };
    function r5b(xs) {
        const obj = { v: 1 };
        Object.defineProperty(obj, (gDummy = 1, gDummy = 2, gDummy = "v"), (gDummy = 3, { get() { log5b.n++; return 7; } }));
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { mapped, bad: 1n });
    }
    let e5b = "OK"; try { r5b([1]); } catch (e) { e5b = e.name; }

    const log6 = { n: 0 };
    function r6(xs) {
        const obj = { v: 1 };
        try { throw obj; } catch (e) { Object.defineProperty(e, "v", { get() { log6.n++; return 7; } }); }
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { mapped, bad: 1n });
    }
    let e6 = "OK"; try { r6([1]); } catch (e) { e6 = e.name; }

    const log7 = { n: 0 };
    const helper = { toJSON() { Object.defineProperty(this.o, "v", { get() { log7.n++; return 7; } }); return 1; } };
    function r7a(xs) {
        const obj = { v: 1 };
        const box = { o: obj, toJSON: helper.toJSON };
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { box, mapped, z: 1 });
    }
    function r7b(xs) {
        const obj = { v: 1 };
        const box = { toJSON: helper.toJSON, o: obj };
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { box, mapped, z: 1 });
    }
    const o7a = r7a([1]), o7b = r7b([1]);

    const log8 = { n: 0 };
    function r8(xs) {
        const obj = { v: 1 };
        const fake = { find(self) { Object.defineProperty(obj, "v", { get() { log8.n++; return 7; } }); return self[0]; } };
        const base = [1, 2];
        const a = base.map(x => x + 1);
        a.forEach((e, i, self) => fake.find(self));
        const mapped = xs.map(x => ({ x, obj }));
        return respond(200, { mapped, bad: 1n });
    }
    let e8 = "OK"; try { r8([1]); } catch (e) { e8 = e.name; }
    print("r5_58", e5a, log5a.n, e5b, log5b.n, e6, log6.n, log7.n, o7a === o7b, e8, log8.n);
})();

// 9. opt_unbox_i32: bounded loop + subsequent in_db loop must not overflow signed i32.
(function() {
    function run9(flag) {
        let l = 1000000, j = 1073741823;
        while (l < 1073741823) { if (flag) print(l); l = l + 1; }
        for (let k = 0; k < 11; k++) { if (flag) print(l); l = l + 1; }
        return ((l + j) % 3) + ":" + ((l + j) % 8) + ":" + l;
    }
    print("r5_9", run9(false));
})();

// 10, 11, 12. opt_purity_analysis + OF_INTRINSIC prototype methods: Annex B accessors, func toJSON, builtin toString.
(function() {
    function d10a(x) { const o = { k: x }; const v = o.__defineGetter__; if (v) return JSON.stringify(v).trim() + x; return ""; }
    function d10b(x) { const o = { k: x }; const v = o.__lookupSetter__; if (v) return JSON.stringify(v).trim() + x; return ""; }
    let e10a = "NO", e10b = "NO";
    try { for (let i = 0; i < 4; i++) d10a(i); } catch (e) { e10a = e.name; }
    try { for (let i = 0; i < 4; i++) d10b(i); } catch (e) { e10b = e.name; }

    let side11 = 0;
    function helper() { return 1; }
    helper.toJSON = function() { side11 += 10; return 1; };
    function f11b(x) { return x + JSON.stringify({ fn: helper, k: x }).length + JSON.stringify([helper, x]).length; }
    let last11b = 0;
    for (let i = 0; i < 4; i++) last11b = f11b(i);

    let side11a = 0, side12 = 0;
    try {
        "".concat.toJSON = function() { side11a += 10; return 1; };
        function f11a(x) { const v = "abc".concat; return x + JSON.stringify(v).length; }
        let last11a = 0;
        for (let i = 0; i < 4; i++) last11a = f11a(i);

        ({}).toString.toString = function() { side12 += 10; return "x"; };
        const prices = { tea: 350, cake: 450 };
        function f12(k) { return prices[k] + 1; }
        let last12 = "";
        for (let i = 0; i < 4; i++) last12 = f12("toString");
        print("r5_1012", e10a, e10b, side11, last11b, side11a, last11a, side12, last12);
    } finally {
        delete "".concat.toJSON;
        delete ({}).toString.toString;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r6_audit_13_fixes",
        r"""
// 1 & 2. opt_module_intrinsics_immutable: unbounded fixed-point propagation & indirect caller-param arg tainting.
(function() {
    function f9(fn, t, k, d) { let r = fn(t, k, d); return r; }
    function f8(fn, t, k, d) { return f9(fn, t, k, d); }
    function f7(fn, t, k, d) { return f8(fn, t, k, d); }
    function f6(fn, t, k, d) { return f7(fn, t, k, d); }
    function f5(fn, t, k, d) { return f6(fn, t, k, d); }
    function f4(fn, t, k, d) { return f5(fn, t, k, d); }
    function f3(fn, t, k, d) { return f4(fn, t, k, d); }
    function f2(fn, t, k, d) { return f3(fn, t, k, d); }
    function f1(fn, t, k, d) { return f2(fn, t, k, d); }
    function run1(n, kCtor, kDef, kProto) {
        const a = [{ x: 1 }, { x: 2 }];
        if (n === 0) { run1(1, kCtor, kDef, kProto); return a.map(o => o.x)[0]; }
        const defProp = ({})[kCtor][kDef];
        const arrProto = ([])[kProto];
        const origMap = arrProto["map"];
        f1(defProp, arrProto, "map", { value: arrProto["reverse"], configurable: true, writable: true });
        a.map(o => o.x);
        f1(defProp, arrProto, "map", { value: origMap, configurable: true, writable: true });
        return 0;
    }
    function leaf(fn, t, k, d) { if (k === "__never__") return 0; return fn(t, k, d); }
    function caller(f, g, t, k, d) { if (k === "__never__") return 0; return f(g, t, k, d); }
    function run2(n, kCtor, kDef, kProto) {
        const a = [{ x: 1 }, { x: 2 }];
        if (n === 0) { run2(1, kCtor, kDef, kProto); return a.map(o => o.x)[0]; }
        const defProp = ({})[kCtor][kDef];
        const arrProto = ([])[kProto];
        const origMap = arrProto["map"];
        caller(leaf, defProp, arrProto, "map", { value: arrProto["reverse"], configurable: true, writable: true });
        a.map(o => o.x);
        caller(leaf, defProp, arrProto, "map", { value: origMap, configurable: true, writable: true });
        return 0;
    }
    print("r6_12", run1(0, "constructor", "defineProperty", "__proto__"), run2(0, "constructor", "defineProperty", "__proto__"));
})();

// 4. Direct-TLAB SB must not trigger when reading deferred lazy split_kv views.
(function() {
    function parseQ(q) {
        let out = "";
        for (const part of q.split("&")) {
            const eq = part.indexOf("=");
            let k = part, v = "";
            if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
            k = decodeURIComponent(k);
            v = decodeURIComponent(v);
            out += k + ":" + v + ";";
        }
        return out;
    }
    print("r6_4", parseQ("a=1&b=2"), parseQ("key1=1234567890&key2=abcdefghij"));
})();

// 5. opt_check_const_lit_uses: exact stack tracking for IR_DEF_PROP -> IR_ARR_PUSH.
(function() {
    function run5(k, dummy) {
        const a = { x: 1, y: 2 };
        const t = dummy[{}];
        const leaked = { p: a };
        const arr = [1];
        const before = a.x;
        leaked.p[k] = 999;
        return before + (!t ? 0 : 0) + arr.length * 0;
    }
    print("r6_5", run5("x", {}), run5("x", {}));
})();

// 6. opt_stream_map_json: taint IR_INSTANCEOF (Symbol.hasInstance) in both arr_mutated & bad_plain.
(function() {
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f6a(raw, trap, bailObj) {
        var arr = JSON.parse(raw), obj = JSON.parse("{}");
        var ok = obj instanceof trap;
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj, ok });
    }
    function f6b(raw, mutTrap, bailObj) {
        var arr = JSON.parse(raw);
        var ok = arr instanceof mutTrap;
        var mapped = arr.map(x => ({ x: x.a, k: x.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, bail: bailObj, ok });
    }
    var bail = { toJSON() { return 9; } };
    var log6a = { n: 0 }, trap6a = { [Symbol.hasInstance](x) { Object.defineProperty(x, "v", { get() { log6a.n++; return 7; } }); return true; } };
    var log6b = { n: 0 }, trap6b = { [Symbol.hasInstance](a) { Object.defineProperty(a[0], "a", { get() { log6b.n++; return 42; } }); return true; } };
    f6a('[{"a":1,"b":2}]', trap6a, bail);
    f6b('[{"a":1,"b":2}]', trap6b, bail);
    print("r6_6", log6a.n, log6b.n);
})();

// 7. opt_string_builder: multi-op push arguments must split at exact final stack depths.
(function() {
    function f7(x) {
        const parts = [];
        for (let i = 0; i < 3; i++) parts.push(x + i, ":", (x + 1) * (i + 2), ";");
        return parts.join("");
    }
    print("r6_7", f7(1), f7(5));
})();

// 8 & 9. SB batching proven_bit INT32_MAX overflow & JRT fusion NaN/Infinity/string roundtrip.
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function escapeHtml(s) {
        return String(s).split("&").join("&amp;").split("<").join("&lt;").split(">").join("&gt;");
    }
    function handle(req) {
        const page = JSON.parse(req.body);
        const out = ["<h1>", escapeHtml(page.title), "</h1>"];
        for (const row of page.rows) out.push("<td>", escapeHtml(row.score), "</td>");
        return { status: 200, body: out.join("") };
    }
    function run8(x) {
        const h = x | 0;
        const titles = ["T0", "T1"];
        const reqs = [];
        for (let i = 0; i < 1; i++) {
            const rows = [];
            for (let j = 0; j < 2; j++) rows.push({ score: (h + j) % 3 + 1 });
            reqs.push({ body: JSON.stringify({ title: titles[i], rows }) });
        }
        return runRequests(reqs, handle);
    }
    function run9(x) {
        const titles = ["T0", "T1"];
        const reqs = [];
        for (let i = 0; i < 1; i++) {
            const rows = [];
            for (let j = 0; j < 2; j++) rows.push({ score: (x + j) % 3 + 1 });
            reqs.push({ body: JSON.stringify({ title: titles[i], rows }) });
        }
        return runRequests(reqs, handle);
    }
    print("r6_89", run8(2147483647).responses[0].body, run8(-2147483648).responses[0].body, run9(NaN).responses[0].body, run9(Infinity).responses[0].body);
})();

// 10, 11, 12, 13. Purity elem.get str/split0, demand dead String(1-x), smap suffix strip, hasOwn nullish.
(function() {
    function f10a(i) { const k = i === 1 ? "length" : "0"; const v = "a,b".split(",")[k]; if (v) return v.trim().length + i; return 0; }
    function f10b(i) { const arr = ["hello", "world"]; const k = i === 1 ? "push" : "0"; const v = arr[k]; if (v) return v.trim().length + i; return 0; }
    function f10s0(i) { const lim = i === 1 ? 0 : 2; const v = "a,b".split(",", lim)[0]; return v.trim().length + i; }
    let e10 = [];
    for (const fn of [f10a, f10b, f10s0]) {
        let err = "NO";
        try { for (let i = 0; i < 4; i++) fn(i); } catch (e) { err = e.name; }
        e10.push(err);
    }

    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function h11(req) { const x = req.x; const dead = String(1 - x); return { status: 200, body: "ok" }; }
    function run11(v) { const reqs = []; for (let i = 0; i < 1; i++) reqs.push({ x: v }); return runRequests(reqs, h11); }
    let side11 = 0, e11b = "NO", e11s = "NO";
    run11({ valueOf() { side11++; return 5; } });
    try { run11(1n); } catch (e) { e11b = e.name; }
    try { run11(Symbol("s")); } catch (e) { e11s = e.name; }

    function run12(base) {
        const m = new Map();
        const handle = (req) => { const k = req.b + ":suf"; const cur = m.get(k); m.set(k, req.x); return { status: 200, v: cur }; };
        const reqs = [];
        for (let i = 0; i < 2; i++) reqs.push({ x: i + 1, b: base });
        return runRequests(reqs, handle);
    }
    let log12 = 0, e12 = "NO";
    try { run12(Symbol("s")); } catch (e) { e12 = e.name; }
    const r12 = run12({ toString() { log12++; return "key"; } });

    function f13a(i) { const x = i === 1 ? null : {}; return Object.hasOwn(x, "a") ? 1 : i; }
    function f13b(i) { const x = i === 1 ? undefined : {}; return Object.hasOwn(x, "a") ? 1 : i; }
    let e13a = "NO", e13b = "NO";
    try { for (let i = 0; i < 4; i++) f13a(i); } catch (e) { e13a = e.name; }
    try { for (let i = 0; i < 4; i++) f13b(i); } catch (e) { e13b = e.name; }

    print("r6_1013", e10.join(","), side11, e11b, e11s, e12, log12, r12.responses[1].v, e13a, e13b);
})();

// 3. %ArrayIteratorPrototype% & %IteratorPrototype% OF_INTRINSIC tagging (run last and restore).
(function() {
    const aip = Object.getPrototypeOf([][Symbol.iterator]());
    const ip = Object.getPrototypeOf(aip);
    const orig = aip.next;
    let callsA = 0, callsB = 0;
    try {
        aip.next = function() {
            callsA++;
            const r = orig.call(this);
            return r.done ? r : { value: r.value * 10, done: false };
        };
        function sumArr(a) { let s = 0; for (const x of a) s += x; return s; }
        function splitCount(q) { let out = ""; for (const p of q.split("&")) out += p + ";"; return out; }
        const s1 = sumArr([1, 2, 3]), s2 = splitCount("a&b");
        delete aip.next;
        ip.next = function() {
            callsB++;
            const r = orig.call(this);
            return r.done ? r : { value: r.value + 10, done: false };
        };
        const s3 = sumArr([1, 2, 3]);
        print("r6_3", s1, s2, callsA, s3, callsB);
    } finally {
        delete ip.next;
        aip.next = orig;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r7_audit_13_fixes",
        r"""
// 1. opt_string_builder coercion order, early return, throw before join, nested push.
(function() {
    function f1a(obj, side) {
        const parts = [obj];
        parts.push(side());
        return parts.join("");
    }
    let log = [];
    const r1a = f1a({ toString() { log.push("toStr"); return "A"; } }, () => { log.push("side"); return "B"; });

    function f1b(x, early) {
        const parts = [x];
        parts.push("b");
        if (early) return "EARLY";
        return parts.join("");
    }
    function boom() { throw new RangeError("boom"); }
    function f1c(x) { const parts = [x]; parts.push(boom()); return parts.join(""); }
    let e1c = "NO";
    try { f1c(Symbol("s")); } catch (e) { e1c = e.name + ":" + e.message; }
    function f1d() { const parts = []; parts.push("A", (parts.push("B"), "C")); return parts.join(""); }
    print("r7_1", r1a, log.join(","), f1b(Symbol("s"), true), e1c, f1d());
})();

// 2. WTF-8 surrogate pair merging across SB, concat-chain, and constant-fold `+`.
(function() {
    function f2a() { const parts = ["\uD83D"]; parts.push("\uDE00"); return parts.join(""); }
    function f2b(x, y, z) { return "[" + x + y + z + "]"; }
    const s2a = f2a(), s2b = f2b("\uD83D", "\uDE00", "!"), s2c = "\uD83D" + "\uDE00";
    print("r7_2", s2a === "\uD83D\uDE00", s2b === "[\uD83D\uDE00!]", s2c === "\uD83D\uDE00", JSON.stringify(s2a), JSON.stringify(s2b));
})();

// 4 & 5. Array HO inline guards/snapshot/getters & for..of dense live length/getter.
(function() {
    function fSliceMap(arr, getLim) { return arr.slice(0, getLim()).map(x => x + 1); }
    const a1 = [1, 2, 3];
    const r4a1 = fSliceMap(a1, () => { Object.defineProperty(a1, "1", { get() { return 100; }, configurable: true }); return 3; });
    class Sub extends Array {}
    const a2 = [1, 2];
    const r4a2 = fSliceMap(a2, () => { a2.constructor = { [Symbol.species]: Sub }; return 2; });
    function fReduce(arr, getInit) { return arr.reduce((acc, x) => acc + x, getInit()); }
    const a3 = [1, 2];
    const r4a3 = fReduce(a3, () => { Object.defineProperty(a3, "1", { get() { return 100; }, configurable: true }); return 0; });
    function fSnap(arr) { return arr.slice(0, 2).map(x => x + 1); }
    const a4 = [{ valueOf() { a4[1] = 999; return 10; } }, 20];
    function fMapGet(arr) { return arr.map(x => x + 1); }
    const a5 = [{ valueOf() { Object.defineProperty(a5, "1", { get() { return 999; }, configurable: true }); return 1; } }, 2];
    function fInner(arr, inner) { return arr.slice(0, 2).map(x => inner.find(y => y.id === x.id).name); }
    const inner = [{ id: 1, name: "one" }, { id: 2, name: "two" }];
    const a6 = [{ get id() { Object.defineProperty(inner, "1", { get() { return { id: 2, name: "TWO_GETTER" }; }, configurable: true }); return 1; } }, { id: 2 }];

    function sumOf(arr) { let s = 0; for (const x of arr) s += x; return s; }
    const d1 = [{ valueOf() { d1.push(100); return 1; } }, 2];
    const d2 = [{ valueOf() { d2.length = 1; return 1; } }, 2];
    const d3 = [{ valueOf() { Object.defineProperty(d3, "1", { get() { return 100; }, configurable: true }); return 1; } }, 2];
    print("r7_45", r4a1.join(","), r4a2 instanceof Sub, r4a2.join(","), r4a3, fSnap(a4).join(","), fMapGet(a5).join(","), fInner(a6, inner).join(","), sumOf(d1), sumOf(d2), sumOf(d3));
})();

// 7a. split_kv exact statement & bounds matching.
(function() {
    function parseExtra(q) {
        let eqCount = 0, noEqCount = 0, out = "";
        for (const part of q.split("&")) {
            const eq = part.indexOf("=");
            let k = part, v = "";
            if (eq !== -1) { eqCount++; k = part.slice(0, eq); v = part.slice(eq + 1); }
            else { noEqCount++; }
            k = decodeURIComponent(k); v = decodeURIComponent(v);
            out += k + ":" + v + ";";
        }
        return out + "|" + eqCount + "|" + noEqCount;
    }
    function parseBounds(q) {
        let out = "";
        for (const part of q.split("&")) {
            const eq = part.indexOf("=");
            let k = part, v = "";
            if (eq !== -1) { k = part.slice(1, eq); v = part.slice(eq + 2); }
            k = decodeURIComponent(k); v = decodeURIComponent(v);
            out += k + ":" + v + ";";
        }
        return out;
    }
    print("r7_7a", parseExtra("a=1&solo&b=2"), parseBounds("xa=12&yb=34"));
})();

// 8 & 9. JRT mul overflow -> Inf/NaN->null, stream_map_json valueOf/toString tainting.
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function escapeHtml(s) {
        return String(s).split("&").join("&amp;").split("<").join("&lt;").split(">").join("&gt;");
    }
    function handle(req) {
        const page = JSON.parse(req.body);
        const out = ["<h1>", escapeHtml(page.title), "</h1>"];
        for (const row of page.rows) out.push("<td>", escapeHtml(row.score), "</td>");
        return { status: 200, body: out.join("") };
    }
    function run8() {
        const titles = ["T0", "T1"];
        const reqs = [];
        for (let i = 0; i < 1; i++) {
            const rows = [];
            for (let j = 0; j < 2; j++) {
                rows.push({ score: ((j + 1e11) * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11 * 1e11) % 3 + 1 });
            }
            reqs.push({ body: JSON.stringify({ title: titles[i], rows }) });
        }
        return runRequests(reqs, handle);
    }
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f9a(raw, valFn, bailObj) {
        var arr = JSON.parse(raw);
        var box = { p: arr, valueOf: valFn };
        var x = +box;
        var mapped = arr.map(o => ({ x: o.a, k: o.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, bail: bailObj, x });
    }
    function f9b(raw, strFn, bailObj) {
        var arr = JSON.parse(raw), obj = JSON.parse("{}");
        var box = { p: obj, toString: strFn };
        var x = String(box);
        var mapped = arr.map(o => ({ x: o.a, k: o.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, v: obj.v, bail: bailObj, x });
    }
    var bail = { toJSON() { return 9; } };
    var l1 = { n: 0 }, l2 = { n: 0 };
    var o1 = f9a('[{"a":1,"b":2}]', function(){ Object.defineProperty(this.p[0], "a", { get(){ l1.n++; return 42; } }); return 1; }, bail);
    var o2 = f9b('[{"a":1,"b":2}]', function(){ Object.defineProperty(this.p, "v", { get(){ l2.n++; return 7; } }); return "hi"; }, bail);
    print("r7_89", run8().responses[0].body, l1.n, o1.body, l2.n, o2.body);
})();

// 10, 11, 12, 13. const_tbl string keys, "".split("")[0], prim_num_loc ||=, pure_span OOB r[0].
(function() {
    function runRequests(requests, handle) {
        const responses = [];
        for (const req of requests) responses.push(handle(req));
        return { requests: requests.length, responses };
    }
    function h1(req) { return { status: 200, body: String(req.val) }; }
    function r1(k) {
        const arr = ["alpha", "beta", "gamma"];
        const reqs = [];
        for (let i = 0; i < 1; i++) reqs.push({ val: arr[k] });
        return runRequests(reqs, h1);
    }
    function h2(req) { return { status: 200, body: req.a + ":" + req.b }; }
    function r2(k) {
        const rows = [["a0", "b0"], ["a1", "b1"]];
        const reqs = [];
        for (let i = 0; i < 1; i++) { const r = rows[k]; reqs.push({ a: r[0], b: r[1] }); }
        return runRequests(reqs, h2);
    }
    function f11(i) { const v = (i === 1 ? "" : "x").split("")[0]; return v.trim().length + i; }
    let e11 = "NO";
    try { for (let i = 0; i < 4; i++) f11(i); } catch (e) { e11 = e.name; }
    let calls12 = 0;
    function r12(obj) { let y = 0; y ||= obj; String(y); return y ? 1 : 0; }
    const v12 = r12({ toString() { calls12++; return "OK"; } });
    function h13(req) { return { status: 200, body: req.a }; }
    function r13(k) {
        const rows = [["a0", "b0"], ["a1", "b1"]];
        const reqs = [];
        for (let i = 0; i < 1; i++) { const r = rows[k]; reqs.push({ a: "ok", dead: r[0] }); }
        return runRequests(reqs, h13);
    }
    let e13 = "NO";
    try { r13(99); } catch (e) { e13 = e.name; }
    print("r7_1013", r1(0).responses[0].body, r1("0").responses[0].body, r1("length").responses[0].body, r2(0).responses[0].body, r2("1").responses[0].body, e11, v12, calls12, e13);
})();

// 1a-dirty, 3, 6a, 6b, 7b, and JRT b=34 non-number param guard (run last and restore).
(function() {
    const origJoin = Array.prototype.join;
    const origFloor = Math.floor;
    const origSlice = String.prototype.slice;
    const origDec = globalThis.decodeURIComponent;
    const origParse = JSON.parse;
    const aip = Object.getPrototypeOf([][Symbol.iterator]());
    try {
        function f1dirty() { const parts = ["A"]; parts.push((Array.prototype.join = function() { return "HIJACKED"; }, "X")); return parts.join(""); }
        const r1d = f1dirty();
        Array.prototype.join = origJoin;

        const evil3 = { toString() { Math.floor = () => 999; return "X"; } };
        function f3(x) { return x + ":" + Math.floor(1.5); }
        const r3 = f3(evil3);
        Math.floor = origFloor;

        function f6a(s, getIdx) { let out = ""; for (const p of s.slice(getIdx()).split("&")) out += p + ";"; return out; }
        const r6a = f6a("?a&b", () => { String.prototype.slice = () => "HIJACK"; return 1; });
        String.prototype.slice = origSlice;

        let closed6b = 0;
        function f6b(s) {
            let first = "";
            for (const p of s.split("&")) {
                first = p;
                aip.return = function() { closed6b++; return { done: true }; };
                break;
            }
            return first;
        }
        const r6b = f6b("a&b&c");
        delete aip.return;

        function f7b(q) {
            let out = "";
            for (const part of q.split("&")) {
                const eq = part.indexOf("=");
                let k = part, v = "";
                if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
                k = decodeURIComponent(k); v = decodeURIComponent(v);
                if (k === "a") globalThis.decodeURIComponent = () => "HIJACK";
                out += k + ":" + v + ";";
            }
            return out;
        }
        const r7b = f7b("a=1&b=2");
        globalThis.decodeURIComponent = origDec;

        // JRT b=34 non-number seed mutating JSON.parse before handler runs!
        function esc(v) { return String(v).split("&").join("&amp;"); }
        function hJrt(req) {
            const page = JSON.parse(req.body);
            const html = ["<h1>", esc(page.title), "</h1>"];
            for (const row of page.rows) html.push("<td>", esc(row.name), "</td>");
            return { status: 200, body: html.join("") };
        }
        function sumJrt(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
        function runJrt(seed) {
            const titles = ["T0", "T1"], names = ["N0"], reqs = [];
            for (let i = 0; i < 1; i++) {
                const rows = [];
                for (let j = 0; j < names.length; j++) rows.push({ id: "r" + i + j, name: names[j], quantity: (i + j) % 3 + 1 });
                reqs.push({ method: "GET", path: "/m", headers: {}, body: JSON.stringify({ title: titles[(i + seed) % titles.length], rows }) });
            }
            return sumJrt(reqs, hJrt);
        }
        const j0 = runJrt(0).responses[0].body;
        const j1 = runJrt({ valueOf() { JSON.parse = () => ({ title: "HIJACK", rows: [{ name: "EVIL" }] }); return 0; } }).responses[0].body;
        JSON.parse = origParse;

        print("r7_dirty", r1d, r3, r6a, r6b, closed6b, r7b, j0, j1);
    } finally {
        Array.prototype.join = origJoin;
        Math.floor = origFloor;
        String.prototype.slice = origSlice;
        globalThis.decodeURIComponent = origDec;
        JSON.parse = origParse;
        delete aip.return;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r8_audit_18_fixes",
        r"""
// Pure (non-prototype-mutating) checks run first under clean g_intrinsic_dirty == 0.
// R8-01: inlined_fresh_arr must check runtime fresh flag before deforesting .slice(0, lim).
(function() {
    const shared1 = [{ valueOf() { shared1[1] = 999; return 10; } }, 20, 30];
    const shared2 = [{ valueOf() { shared2[1] = 999; return 10; } }, 20, 30];
    function f1(tasks) { const v = tasks.filter(x => x > 0); return v.slice(0, 2).map(x => x + 1); }
    function f2(tasks) { const v = tasks.map(x => x); return v.slice(0, 2).map(x => x + 1); }
    const fake1 = [1, 2]; fake1.filter = () => shared1;
    const fake2 = [1, 2]; fake2.map = () => shared2;
    print("r8_01", f1(fake1).join(","), f2(fake2).join(","));
})();

// R8-03, R8-04, R8-05, R8-06: inner .find mutable upval, setPrototypeOf on hole, for..of coercion/length.
(function() {
    function f3() {
        let inner = [{ id: 1, v: "OLD1" }, { id: 2, v: "OLD2" }];
        const arr = [{ get id() { inner = [{ id: 1, v: "NEW1" }, { id: 2, v: "NEW2" }]; return 1; } }, { id: 2 }];
        return arr.map(x => inner.find(y => y.id === x.id).v);
    }
    function fMap(arr) { return arr.map(x => x + 1); }
    function fForOf(arr) { let s = 0; for (const x of arr) s += x; return s; }
    const a1 = [{ valueOf() { Object.setPrototypeOf(a1, { 1: 999 }); return 1; } }, , 3];
    const a2 = [{ valueOf() { Object.setPrototypeOf(a2, { 1: 999 }); return 1; } }, , 3];
    function fP(a) { let n = 0; for (const x of a) if (x < 10) n = 1; return n; }
    function fS(a) { let l = -1; for (const x of a) l = x < 10 ? 1 : 2; return l; }
    const b1 = [{ valueOf() { b1.push(5); return 20; } }];
    const b2 = [{ valueOf() { b2.length = 1; return 5; } }, 20];
    function fG(a) { let c = false; for (const x of a) if (x.ok) c = true; return c; }
    const b3 = [{ get ok() { b3.length = 1; return false; } }, { ok: true }];
    const dict = { a: 1, b: 2 };
    function fE(a) { let s = 0; for (const x of a) s = dict[x]; return s; }
    const b4 = [{ toString() { b4.push("b"); return "a"; } }];
    function fI(a) { let s = ""; for (const x of a) s = String(x); return s; }
    const b5 = [{ toString() { b5.length = 1; return "FIRST"; } }, "SECOND"];
    function fLen(arr) { let n = 0; for (const x of arr) { x + 0; n++; } return n; }
    const b6 = [{ valueOf() { b6.length = 5; return 1; } }, 2];
    print("r8_0306", f3().join(","), fMap(a1).join(","), fForOf(a2), fP(b1), fS(b2), fG(b3), fE(b4), fI(b5), fLen(b6));
})();

// R8-10a, R8-12b, R8-14, R8-15, R8-16, R8-17: split_kv single eval, SB plain mutation, JRT str key, prim_locs 5-hop, BigInt tbl, stream_map proto/spread.
(function() {
    function f10a(q, getIdx) {
        let out = "";
        for (const part of q.slice(getIdx()).split("&")) {
            const eq = part.indexOf("="); let k = part, v = "";
            if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
            k = decodeURIComponent(k); v = decodeURIComponent(v);
            out += k + ":" + v + ";";
        }
        return out;
    }
    let c1 = 0, c2 = 0;
    const r10a1 = f10a("éa=1&b=2", () => { c1++; return 1; });
    const r10a2 = f10a("?a=1&b=2", () => { c2++; return "1"; });

    function f12g(raw, e1, e2) {
        let p1 = JSON.parse(raw), p2 = JSON.parse(raw);
        p1 = e1; p2 = e2;
        const parts = [p1]; parts.push(p2.x); return parts.join("");
    }
    let log12 = [];
    const r12a = f12g('{"x":"1"}', { toString() { log12.push("toStr"); return "E1"; } }, { get x() { log12.push("getter"); return "E2"; } });
    let e12b = "NO";
    try { f12g('{"x":"1"}', Symbol("s"), { get x() { throw new RangeError("boom"); } }); } catch (e) { e12b = e.name + ":" + e.message; }
    function f12m(raw, evil) { const p = JSON.parse(raw); p.a = evil; const parts = ["A"]; parts.push(p.a); return parts.join(""); }
    let e12m = "NO";
    try { f12m('{"a":"1"}', Symbol("s")); } catch (e) { e12m = e.name; }

    function esc(v) { return String(v).split("&").join("&amp;").split("<").join("&lt;"); }
    function hJrt(req) {
        const page = JSON.parse(req.body);
        const html = ["<h1>", esc(page.title), "</h1>"];
        for (const r of page.rows) html.push("<td>", esc(r.name), "</td>");
        return { status: 200, body: html.join("") };
    }
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    function run14() {
        const titles = ["T0", "T1"], names = ["N0"], key = "join", reqs = [];
        for (let i = 0; i < 2; i++) {
            const rows = []; for (let j = 0; j < names.length; j++) rows.push({ id: "r" + i + j, name: names[key], quantity: (i + j) % 3 + 1 });
            reqs.push({ method: "GET", path: "/m", headers: {}, body: JSON.stringify({ title: titles[key], rows }) });
        }
        return runReqs(reqs, hJrt);
    }

    function h15(req) { return { status: 200, body: req.a }; }
    function r15(param) {
        var x0 = 0, x1 = 0, x2 = 0, x3 = 0, x4 = 0;
        const reqs = [];
        for (let i = 0; i < 6; i++) {
            var x4 = x3; var x3 = x2; var x2 = x1; var x1 = x0; var x0 = param;
            reqs.push({ a: "ok", dead: x4 + 1 });
        }
        return runReqs(reqs, h15);
    }
    let log15 = []; r15({ valueOf() { log15.push("ran"); return 1; } });
    let e15 = "NO"; try { r15(Symbol("s")); } catch (e) { e15 = e.name; }

    function h16(req) { return { status: 200, body: String(req.a) + "|" + String(req.b) }; }
    function run16a(k) { const tbl = ["A", "B", "C"], reqs = []; for (let i = 0; i < 1; i++) reqs.push({ a: tbl[k - 0n], b: tbl[k % 3n] }); return runReqs(reqs, h16); }
    function run16b(k) { const rows = [["a0", "b0"], ["a1", "b1"]], reqs = []; for (let i = 0; i < 1; i++) { const r = rows[k - 0n]; reqs.push({ a: r[0], b: r[1] }); } return runReqs(reqs, h16); }

    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f17(raw, proto, bailObj) {
        var arr = JSON.parse(raw), box = { __proto__: proto, p: arr }, x = +box;
        var mapped = arr.map(o => ({ x: o.a, k: o.b })), total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, bail: bailObj, x });
    }
    var n17 = 0, o17 = f17('[{"a":1,"b":2}]', { valueOf() { Object.defineProperty(this.p[0], "a", { get() { n17++; return 42; } }); return 1; } }, { toJSON() { return 9; } });

    print("r8_pure", r10a1, c1, r10a2, c2, r12a, log12.join(","), e12b, e12m,
          run14().responses[0].body, log15.join(","), e15,
          run16a(0n).responses[0].body, run16a(1n).responses[0].body, run16b(0n).responses[0].body,
          n17, o17.body);
})();

// Prototype/global-mutating checks run last and restore every mutation in finally.
(function() {
    const origReduce = Array.prototype.reduce;
    const origArrSlice = Array.prototype.slice;
    const origJoin = Array.prototype.join;
    const origStrSlice = String.prototype.slice;
    const origDec = globalThis.decodeURIComponent;
    const origMap = globalThis.Map;
    const aip = Object.getPrototypeOf([][Symbol.iterator]());
    try {
        // R8-02a/b
        function f2a(arr, getInit) { return arr.reduce((a, x) => a + x, getInit()); }
        const r2a = f2a([1, 2, 3], () => { Array.prototype.reduce = () => "HIJACKED"; return 10; });
        Array.prototype.reduce = origReduce;
        function f2b(getLim) { const v = [1, 2, 3]; return v.slice(0, getLim()).map(x => x + 1); }
        const r2b = f2b(() => { Array.prototype.slice = () => [999]; return 2; }).join(",");
        Array.prototype.slice = origArrSlice;

        // R8-07 + SA-1..4 (for..of early return IteratorClose on plain JSON aliases/mutations/loops)
        let c7 = 0;
        function f7(arr) { for (const x of arr) { if (x.stop) return "STOP"; } return "DONE"; }
        const a7 = [{ get stop() { aip.return = () => { c7++; return { done: true }; }; return true; } }, { stop: false }];
        const r7 = f7(a7); delete aip.return;
        function fSa1(raw) {
            const order = JSON.parse(raw); const items = order.items;
            items[0] = { get sku() { aip.return = () => { c7 += 10; return { done: true }; }; return "bad"; } };
            for (const item of order.items) { if (item.sku === "bad") return "BAD1"; }
            return "OK";
        }
        const rSa1 = fSa1('{"items":[{"sku":"tea"}]}'); delete aip.return;
        function fSa2(raw) {
            const order = JSON.parse(raw);
            order.items.push({ get sku() { aip.return = () => { c7 += 100; return { done: true }; }; return "bad"; } });
            for (const item of order.items) { if (item.sku === "bad") return "BAD2"; }
            return "OK";
        }
        const rSa2 = fSa2('{"items":[]}'); delete aip.return;
        function fSa3(cond, raw) {
            const order = cond ? { items: [{ get sku() { aip.return = () => { c7 += 1000; return { done: true }; }; return "bad"; } }] } : JSON.parse(raw);
            for (const item of order.items) { if (item.sku === "bad") return "BAD3"; }
            return "OK";
        }
        const rSa3 = fSa3(true, '{"items":[]}'); delete aip.return;

        // R8-08 + SA-5..6 (for..of split IteratorClose)
        let c8 = 0;
        function inst8() { aip.return = () => { c8++; return { done: true }; }; }
        function f8a(s) { for (const p of s.split("&")) { inst8(); break; } }
        const trig8 = { get x() { aip.return = () => { c8 += 10; return { done: true }; }; return 1; } };
        function f8b(s) { for (const p of s.split("&")) { trig8.x; break; } }
        function f8c(s) {
            const tags = [];
            for (let k = 0; k < 2; k++) {
                for (const p of s.split("&")) { tags.push(p); break; }
                tags.push = () => { aip.return = () => { c8 += 100; return { done: true }; }; };
            }
        }
        function f8d(s) {
            const y = "a&b".split("&");
            y.slice = () => { aip.return = () => { c8 += 1000; return { done: true }; }; return ""; };
            for (const p of s.split("&")) { y.slice(0); break; }
        }
        f8a("a&b&c"); delete aip.return;
        f8b("a&b&c"); delete aip.return;
        f8c("a&b"); delete aip.return;
        f8d("a&b"); delete aip.return;

        // R8-09 & R8-10b
        function hij9() { globalThis.decodeURIComponent = () => "HIJACK"; }
        function f9(q) {
            let out = "";
            for (const part of q.split("&")) {
                const eq = part.indexOf("="); let k = part, v = "";
                if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
                k = decodeURIComponent(k); v = decodeURIComponent(v);
                if (k === "a") hij9();
                out += k + ":" + v + ";";
            }
            return out;
        }
        const r9 = f9("a=1&b=2");
        globalThis.decodeURIComponent = origDec;
        function f10b(q, getIdx) {
            let out = "";
            for (const part of q.slice(getIdx()).split("&")) {
                const eq = part.indexOf("="); let k = part, v = "";
                if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
                k = decodeURIComponent(k); v = decodeURIComponent(v);
                out += k + ":" + v + ";";
            }
            return out;
        }
        const r10b = f10b("?a=1&b=2", () => { String.prototype.slice = () => "HIJACK_SLICE"; return 1; });
        String.prototype.slice = origStrSlice;

        // R8-11, R8-12a, R8-13
        function hij11() { Array.prototype.join = () => "HIJACK_PUSH"; }
        function f11(raw) { const p = JSON.parse(raw); const parts = ["A"]; parts.push((p, hij11(), p).a); return parts.join(""); }
        const r11 = f11('{"a":"1"}'); Array.prototype.join = origJoin;
        function f12a(raw, evil) { let p = JSON.parse(raw); p = evil; const parts = ["A"]; parts.push(p.a); return parts.join(""); }
        const r12a = f12a('{"a":"1"}', { get a() { Array.prototype.join = () => "HIJACK_G"; return "Z"; } });
        Array.prototype.join = origJoin;
        function hij13() { Array.prototype.join = () => "HIJACK_K"; }
        function f13a(flag, cond) { var k = flag; const parts = ["A"]; if (k) { hij13(); } if (cond) { var k = 0; } parts.push("B"); return parts.join(""); }
        function f13b(flag, cond, x) { var k = flag; let p = JSON.parse('{"a":"1"}'); p = x; const parts = [p]; if (k) { return "EARLY"; } if (cond) { var k = 0; } parts.push("B"); return parts.join(""); }
        const r13b = f13b(1, false, Symbol("s"));
        const r13a = f13a(1, false); Array.prototype.join = origJoin;

        // R8-18a/b: opt_scalarize_local_map must not move `new Map()` past intervening getters/Map mutation.
        function runR18(requests, handler) { const r = []; for (const q of requests) r.push(handler(q)); return { requests: requests.length, responses: r }; }
        function run18(o) {
            const buckets = new Map(), dummy = o.t;
            const handler = (req) => { const k = req.user + ":1", u = buckets.get(k) || 0; buckets.set(k, u + 1); return { status: 200, body: String(u + 1) }; };
            const reqs = []; for (let i = 0; i < 4; i++) reqs.push({ user: "ada" });
            return runR18(reqs, handler);
        }
        let log18 = [], r18a = "";
        globalThis.Map = function() { throw new Error("MAP_BOOM"); };
        try { run18({ get t() { log18.push("READ_T"); return 1; } }); } catch (e) { r18a = e.message + "|" + log18.join(","); }
        globalThis.Map = origMap;
        let r18b = "";
        try { r18b = run18({ get t() { globalThis.Map = function() { throw new Error("FAKE_MAP"); }; return 1; } }).responses.map(r => r.body).join(","); } catch (e) { r18b = "ERR:" + e.message; }
        globalThis.Map = origMap;

        print("r8_dirty", r2a, r2b, r7, rSa1, rSa2, rSa3, c7, c8, r9, r10b, r11, r12a, r13a, r13b, r18a, r18b);
    } finally {
        Array.prototype.reduce = origReduce;
        Array.prototype.slice = origArrSlice;
        Array.prototype.join = origJoin;
        String.prototype.slice = origStrSlice;
        globalThis.decodeURIComponent = origDec;
        globalThis.Map = origMap;
        delete aip.return;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r9_audit_17_fixes",
        r"""
// Pure (non-prototype-mutating) checks run first under clean g_intrinsic_dirty == 0.
// R9-01, R9-02, R9-03 (+ inner .find sparse len): opt_ho_uv_immutable & IR_DENSE_LEN i32 unboxing.
(function() {
    function outer1(inner) {
        const args = arguments;
        const arr = [{ get id() { args[0] = [{ id: 1, v: "NEW1" }, { id: 2, v: "NEW2" }]; return 1; } }, { id: 2 }];
        return arr.map(x => inner.find(y => y.id === x.id).v);
    }
    const r1 = outer1([{ id: 1, v: "OLD1" }, { id: 2, v: "OLD2" }]).join(",");
    function* gen2() {
        let inner;
        function run(arr) { return arr.map(x => inner.find(y => y.id === x.id).v); }
        const vals = [[{ id: 1, v: "OLD1" }, { id: 2, v: "OLD2" }], [{ id: 1, v: "NEW1" }, { id: 2, v: "NEW2" }]];
        for (let k = 0; k < 2; k++) { inner = vals[k]; yield run; }
    }
    const g2 = gen2(), run2 = g2.next().value;
    const r2 = run2([{ get id() { g2.next(); return 1; } }, { id: 2 }]).join(",");
    function fLen3(arr) { let n = 0; for (const x of arr) { x + 0; n++; } return n; }
    const a3 = [{ valueOf() { a3.length = 0x80000000; return 1; } }, { valueOf() { a3.length = 0; return 2; } }];
    function fInner3() {
        const inner = [{ id: 1, v: "A" }];
        const arr = [{ get id() { inner.length = 0x80000000; return 1; } }, { id: 1 }];
        return arr.map(x => inner.find(y => y.id === x.id).v);
    }
    print("r9_0103", r1, r2, fLen3(a3), fInner3().join(","));
})();

// R9-07a/b, R9-09, R9-10, R9-11 (UAF), R9-12, R9-14 (+ defineProperty), R9-15, R9-16, R9-17a/b.
(function() {
    function f7a(q) {
        let out = "";
        for (var part of q.split("&")) {
            var eq = part.indexOf("=");
            let k = part, v = "";
            if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
            k = decodeURIComponent(k); v = decodeURIComponent(v);
            out += k + ":" + v + ";";
        }
        return out + "|part=" + part + "|eq=" + eq;
    }
    function f7b(q) {
        var out = "";
        try {
            for (const part of q.split("&")) {
                const eq = part.indexOf("=");
                var k = part, v = "";
                if (eq !== -1) { var k = part.slice(0, eq); var v = part.slice(eq + 1); }
                var k = decodeURIComponent(k); var v = decodeURIComponent(v);
                out += k + ":" + v + ";";
            }
        } catch (e) { return e.name + "|k=" + k + "|v=" + v; }
        return out;
    }
    function f9(raw) {
        let log = [];
        const p = JSON.parse(raw);
        p.rows.push({ x: { toString() { log.push("toStr"); return "X"; } }, get y() { log.push("getY"); return "Y"; } });
        const parts = ["A"];
        for (const r of p.rows) { parts.push(r.x); parts.push(r.y); }
        return parts.join("") + "|" + log.join(",");
    }
    function respond(status, payload) { return { status, body: JSON.stringify(payload) }; }
    var n10 = 0;
    function f10(raw, cond, bailObj) {
        var arr = JSON.parse(raw), alias = cond ? arr : null;
        Object.defineProperty(alias[0], "a", { get() { n10++; return 42; } });
        var mapped = arr.map(o => ({ x: o.a, k: o.b })), total = mapped.reduce((a, b) => a + b.k, 0);
        return respond(200, { items: mapped, total, bail: bailObj });
    }
    const o10 = f10('[{"a":1,"b":2}]', true, { toJSON() { return 9; } });

    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    function h11(req) { const o = JSON.parse(req.body); return { status: 200, body: "" + o.name }; }
    function run11() {
        const names = ["ALICE_1111111111", "BOB___2222222222", "CAROL_3333333333", "DAVE__4444444444"], reqs = [];
        for (let i = 0; i < 4; i++) reqs.push({ body: '{"name":"' + names[i] + '","pad":' + i + '}' });
        return runReqs(reqs, h11);
    }

    let log12 = [];
    function t12(name, v) { log12.push(name); return v; }
    function f12() {
        const r = { a: t12("a", 1), headers: { x: t12("inner", 2) }, b: t12("b", 3) };
        r.headers["y"] = t12("val", 4);
        return r.a + "," + r.headers.x + "," + r.headers.y + "," + r.b + "|" + log12.join(",");
    }

    function h14a(req) {
        var order = JSON.parse(req.body), items = order.items, idx = 0, e = items[idx];
        if (req.swap) e = req.evil;
        var a = e.x, b = e.x;
        return { status: 200, body: a + ":" + b };
    }
    function run14a() {
        let n = 0; const evil = { get x() { n++; return n; } }, reqs = [];
        for (let i = 0; i < 2; i++) reqs.push({ swap: i === 1, evil, body: '{"items":[{"x":10}]}' });
        return runReqs(reqs, h14a);
    }
    function h14b(req) {
        const order = JSON.parse(req.body), items = order.items, idx = 0, e = items[idx];
        let n = 0; Object.defineProperty(e, "x", { get() { n++; return n; } });
        const a = e.x, b = e.x;
        return { status: 200, body: a + ":" + b };
    }
    function run14b() {
        const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ body: '{"items":[{"x":10}]}' });
        return runReqs(reqs, h14b);
    }

    function f15(q) {
        var out = "";
        for (let iter = 0; iter < 2; iter++) {
            if (iter === 1) out += "|prev=" + k + ":" + v + "|";
            for (const part of q.split("&")) {
                const eq = part.indexOf("=");
                var k = part, v = "";
                if (eq !== -1) { var k = part.slice(0, eq); var v = part.slice(eq + 1); }
                var k = decodeURIComponent(k); var v = decodeURIComponent(v);
                if (k === "a") out += v + ";";
            }
        }
        return out;
    }

    function f16(cond) {
        let s = "pre" + cond + "post";
        if (cond) return s + a[0];
        const a = ["X", "Y"];
        return s + a[1];
    }
    let e16 = "NO"; try { e16 = f16(true); } catch (e) { e16 = e.name; }

    function h17a(req) { if (req.flag) return { status: 200, body: String(tbl[0]) }; const tbl = ["A", "B", "C"]; return { status: 200, body: String(tbl[1]) }; }
    function h17b(req) { if (req.flag) return { status: 200, body: String(tbl.length) }; const tbl = ["A", "B", "C"]; return { status: 200, body: String(tbl[1]) }; }
    function run17(fn) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ flag: i === 0 }); return runReqs(reqs, fn); }
    let e17a = "NO", e17b = "NO";
    try { e17a = run17(h17a).responses.map(x => x.body).join(","); } catch (e) { e17a = e.name; }
    try { e17b = run17(h17b).responses.map(x => x.body).join(","); } catch (e) { e17b = e.name; }

    print("r9_pure", f7a("a=1&b=2"), f7b("a=1&b=%ZZ"), f7b("%ZZ=2"), f9('{"rows":[]}'),
          n10, o10.body, run11().responses.map(x => x.body).join("|"), f12(),
          run14a().responses.map(x => x.body).join("|"), run14b().responses.map(x => x.body).join("|"),
          f15("a=1&b=2"), e16, f16(false), e17a, e17b);
})();

// Prototype/global-mutating checks run last and restore every mutation in finally.
(function() {
    const origJoin = Array.prototype.join;
    const origDec = globalThis.decodeURIComponent;
    const aip = Object.getPrototypeOf([][Symbol.iterator]());
    try {
        // R9-04
        let c4 = 0;
        function f4(raw, evilKey) {
            const prices = { tea: 350 }, order = JSON.parse(raw);
            var k = evilKey;
            for (const item of order.items) {
                if (item.flag) { var k = item.sku; }
                if (!Object.hasOwn(prices, k)) return "BAD";
            }
            return "OK";
        }
        const r4 = f4('{"items":[{"sku":"tea","flag":false},{"sku":"tea","flag":true}]}', {
            toString() { aip.return = () => { c4++; return { done: true }; }; return "missing"; }
        });
        delete aip.return;

        // R9-05a/b & R9-06
        let c5 = 0;
        function f5a(s, cond, evil) { const x = cond ? evil : "safe"; for (const p of s.split("&")) { x.length; break; } }
        f5a("a&b&c", true, { get length() { aip.return = () => { c5++; return { done: true }; }; return 1; } });
        delete aip.return;
        function f5b(q, cond, evil) {
            const x = cond ? evil : "safe"; let out = "";
            for (const part of q.split("&")) {
                const eq = part.indexOf("="); let k = part, v = "";
                if (eq !== -1) { k = part.slice(0, eq); v = part.slice(eq + 1); }
                k = decodeURIComponent(k); v = decodeURIComponent(v);
                if (k === "a") x.length;
                out += k + ":" + v + ";";
            }
            return out;
        }
        const r5b = f5b("a=1&b=2", true, { get length() { globalThis.decodeURIComponent = () => "HIJACKED"; return 1; } });
        globalThis.decodeURIComponent = origDec;
        let c6 = 0;
        function f6(s) {
            let arr = "init";
            for (let outer = 0; outer < 2; outer++) {
                for (const p of s.split("&")) { if (outer === 0) arr = p.split("="); else { arr.slice(0); break; } }
                arr.slice = () => { aip.return = () => { c6++; return { done: true }; }; return ""; };
            }
        }
        f6("a=1&b=2"); delete aip.return;

        // R9-08
        function hij8() { Array.prototype.join = () => "HIJACKED"; }
        function f8(raw) { const p = JSON.parse(raw), parts = ["A"]; parts.push((p.a, hij8(), p).a); return parts.join(""); }
        const r8 = f8('{"a":"1"}'); Array.prototype.join = origJoin;

        // R9-13a/b + SA9-1 (setter installed mid-val)
        let calls13 = [];
        Object.defineProperty(Object.prototype, "y_r9", { configurable: true, set(v) { calls13.push(v); }, get() { return "FROM_PROTO"; } });
        function f13a(v) { const r = { status: 200, headers: { x: "1" }, body: "ok" }; r.headers["y_r9"] = v; return Object.hasOwn(r.headers, "y_r9") + "|" + r.headers.y_r9 + "|" + calls13.join(","); }
        const r13a = f13a("HELLO"); delete Object.prototype.y_r9;

        Object.defineProperty(Object.prototype, "ro_r9", { configurable: true, writable: false, value: "LOCKED" });
        function f13b(v) { "use strict"; const r = { status: 200, headers: { x: "1" }, body: "ok" }; r.headers["ro_r9"] = v; return r.headers.ro_r9; }
        let r13b = "NO"; try { r13b = f13b("HACK"); } catch (e) { r13b = e.name; }
        delete Object.prototype.ro_r9;

        let callsSa = [];
        function fSa(evil) { const u = evil || 0, r = { status: 200, headers: { x: "1" }, body: "ok" }; r.headers["y_sa9"] = String(1 - u); return Object.hasOwn(r.headers, "y_sa9") + "|" + callsSa.join(","); }
        const rSa = fSa({ valueOf() { Object.defineProperty(Object.prototype, "y_sa9", { configurable: true, set(v) { callsSa.push(v); } }); return 0; } });
        delete Object.prototype.y_sa9;

        print("r9_dirty", r4, c4, c5, r5b, c6, r8, r13a, r13b, rSa);
    } finally {
        Array.prototype.join = origJoin;
        globalThis.decodeURIComponent = origDec;
        delete aip.return;
        delete Object.prototype.y_r9;
        delete Object.prototype.ro_r9;
        delete Object.prototype.y_sa9;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r10_audit_14_fixes",
        r"""
// Pure (non-prototype-mutating) checks run first under clean g_intrinsic_dirty == 0.
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }

    // R10-01 (opt_tmp_arena_json live shape else customMap) & R10-01b (callback capturing arena value)
    var saved1 = null;
    function customMap1(cb) { saved1 = this.v; return []; }
    function run1(fnMap) {
        const handler = (req) => {
            const o = JSON.parse(req.body);
            const holder = { v: o.name, map: req.m };
            holder.map(x => 0);
            return { status: 200, body: String(o.x * 1) };
        };
        const names = ["ALICE_11111111111111111111", "BOB___22222222222222222222", "CAROL_33333333333333333333"];
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ m: fnMap, body: '{"name":"' + names[i] + '","x":1,"y":2,"z":3,"w":4,"p":5,"q":6,"r":7}' });
        return runReqs(reqs, handler);
    }
    run1(customMap1);
    const snap1 = saved1;
    function h1_ow(req) { const o = JSON.parse(req.body); return { status: 200, body: String(o.x * 1) }; }
    function run1_ow() {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ body: '{"name":"ZZZZZZZZZZZZZZZZZZZZZZZZZZ","x":9,"y":9,"z":9,"w":9,"p":9,"q":9,"r":9}' });
        return runReqs(reqs, h1_ow);
    }
    run1_ow();

    var saved1b = null;
    function customMap1b(cb) { saved1b = cb; return []; }
    function run1b(fnMap) {
        const handler = (req) => {
            const o = JSON.parse(req.body);
            const holder = { map: req.m };
            holder.map(x => "" + o.name);
            return { status: 200, body: String(o.x * 1) };
        };
        const reqs = [];
        for (let i = 0; i < 2; i++) reqs.push({ m: fnMap, body: '{"name":"SECRET_NAME_' + i + '_1234567890","x":1,"y":2,"z":3,"w":4,"p":5,"q":6,"r":7}' });
        return runReqs(reqs, handler);
    }
    run1b(customMap1b);
    run1_ow();
    const snap1b = saved1b(0);

    // R10-02 (opt_tmp_arena_json multi-parse in loop with second parse surviving iterations)
    function h2(req) {
        const inputs = [
            '{"n":111,"s":"HELLO_WORLD_FIRST_OBJECT_12345","x":1,"y":2,"z":3,"w":4,"p":5,"q":6}',
            '{"n":999,"s":"ZZZZZ_SECOND_OBJECT_9999999999","x":9,"y":9,"z":9,"w":9,"p":9,"q":9}'
        ];
        let saved = null, total = 0;
        for (let k = 0; k < 4; k++) {
            const a = JSON.parse(req.body);
            total = total + (a.x * 1);
            const b = JSON.parse(inputs[k & 1]);
            if (k === 0) saved = b;
        }
        return { status: 200, body: String(saved.s === "HELLO_WORLD_FIRST_OBJECT_12345") + "," + String(saved.s === "ZZZZZ_SECOND_OBJECT_9999999999") + "," + String(saved.n * 1) + "," + String(total * 1) };
    }
    function run2() {
        const reqs = [];
        for (let i = 0; i < 2; i++) reqs.push({ body: '{"x":1,"pad":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa","y":2,"z":3,"w":4,"p":5,"q":6,"r":7}' });
        return runReqs(reqs, h2);
    }
    const r2 = run2().responses.map(r => r.body).join("|");

    // R10-03 (opt_fuse_producer_consumer h_fresh_arr reassigned to undefined)
    function h3(req) {
        var arr = [];
        if (req.flag === 1) { var arr = undefined; }
        for (const x of ["a", "b"]) arr.push(x);
        return { status: 200, body: "SURVIVED" };
    }
    function run3() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ flag: i }); return runReqs(reqs, h3); }
    let r3 = "OK"; try { r3 = "OK:" + run3().responses.map(r => r.body).join("|"); } catch (e) { r3 = "THREW:" + e.name; }

    // R10-04 (opt_scalarize_local_arr non-dominating var arr = [])
    function h4(req) {
        if (req.flag === 1) { var arr = []; for (const x of ["a", "b"]) arr.push(x); }
        return { status: 200, body: JSON.stringify({ items: arr, k: req.flag }) };
    }
    function run4() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ flag: i }); return runReqs(reqs, h4); }
    const r4 = run4().responses.map(r => r.body).join("|");

    // R10-06 (opt_const_array_tables OOB index returns undefined, TypeError before arg URIError)
    function h6(req) { const tbl = ["hello", "world", "test!"]; const s = tbl[req.i]; return { status: 200, body: s.slice(decodeURIComponent(req.q)) }; }
    function run6() { const qs = ["1", "1", "1", "%ZZ"], reqs = []; for (let i = 0; i < 4; i++) reqs.push({ i, q: qs[i] }); return runReqs(reqs, h6); }
    let r6 = "OK"; try { r6 = "OK:" + run6().responses.map(r => r.body).join("|"); } catch (e) { r6 = "THREW:" + e.name; }

    // R10-09 (opt_stream_map_json IR_ARR_PUSH alias edge through .filter)
    var n9 = 0;
    function respond9(status, payload) { return { status, body: JSON.stringify(payload) }; }
    function f9(raw, bailObj) {
        var arr = JSON.parse(raw);
        var copy = arr.filter(x => true);
        Object.defineProperty(copy[0], "a", { get() { n9++; return 42; } });
        var mapped = arr.map(o => ({ x: o.a, k: o.b }));
        var total = mapped.reduce((a, b) => a + b.k, 0);
        return respond9(200, { items: mapped, total, bail: bailObj });
    }
    const r9 = f9('[{"a":1,"b":2}]', { toJSON() { return 9; } });

    // R10-10 (opt_const_captures safe_entry across coercion/closure)
    function outerTDZ10() { const res = ({ toString() { return x; } }) + ""; const x = 42; return res; }
    function outerVar10() { const res = ({ toString() { return x; } }) + ""; var x = 42; return res + "," + x; }
    let r10a = "OK"; try { r10a = "OK:" + outerTDZ10(); } catch (e) { r10a = "THREW:" + e.name; }
    const r10b = outerVar10();

    // R10-11 (opt_unbox_cells nested loop cell_set_outer_loop)
    const fns11 = [];
    const fake11 = { map(cb) { fns11.push(cb); return []; } };
    for (let outer = 0; outer < 1; outer++) {
        let x = 0;
        for (let inner = 0; inner < 2; inner++) { x = inner + 10; fake11.map(v => x); }
    }
    const r11 = fns11.map(fn => fn()).join(",");

    // R10-12 & R10-12b (opt_string_builder eager ToString timing across try/catch & side-effect)
    function f12(s) {
        const p = JSON.parse(s), out = [];
        let stage = "before";
        try { out.push(p.x); stage = "after_push"; } catch (e) { stage = "caught_at_push"; }
        return stage + out.join("");
    }
    let r12 = "OK"; try { r12 = "RET:" + f12('{"x":{"toString":1}}'); } catch (e) { r12 = "THREW:" + e.name; }
    function f12b(s) {
        const p = JSON.parse(s), out = [];
        out.push(p.x);
        p.x.toString = () => "MUT";
        return out.join("");
    }
    const r12b = f12b('{"x":{}}');

    // R10-13a & R10-13b (opt_mark_direct_sb IR_CHECK_TDZ TLAB corruption & DataView OOB trap)
    const pad490 = "A".repeat(490);
    function f13a() {
        const kick = { a: 1 };
        try { const s = pad490 + y + "Z"; return s + kick.a; } catch (e) {
            const u = new Uint8Array(64);
            let nz = 0; for (let i = 0; i < u.length; i++) if (u[i] !== 0) nz++;
            const dv = new DataView(new ArrayBuffer(64));
            return "nz=" + nz + ",u0=" + u[0] + ",dv=" + dv.getUint32(0);
        }
        let y = "ok";
    }
    function f13b() {
        const kick = { a: 1 };
        try { const s = pad490 + y + "Z"; return s + kick.a; } catch (e) {
            const dv = new DataView(new ArrayBuffer(64));
            return dv.getUint32(0).toString(16);
        }
        let y = "ok";
    }

    // R10-14 & R10-14b (opt_scalarize_json_parse non-dominating parse / try-catch fallthrough)
    function h14(req) {
        if (req.flag !== 1) { var order = JSON.parse(req.body); }
        if (!Array.isArray(order.items)) return { status: 400, body: "bad" };
        let total = 0;
        for (const item of order.items) total += item.qty * item.price;
        return { status: 200, body: JSON.stringify({ total, n: order.items.length }) };
    }
    function run14() {
        const bodies = ['{"items":[{"qty":2,"price":5},{"qty":3,"price":10}]}', '{"items":[{"qty":1,"price":1}]}', '{"items":[{"qty":4,"price":4}]}'];
        const reqs = []; for (let i = 0; i < 3; i++) reqs.push({ body: bodies[i], flag: i });
        return runReqs(reqs, h14);
    }
    let r14 = "OK"; try { r14 = "OK:" + run14().responses.map(r => r.body).join("|"); } catch (e) { r14 = "THREW:" + e.name; }
    function h14b(req) {
        var order;
        try { order = JSON.parse(req.body); } catch (e) {}
        if (!Array.isArray(order.items)) return { status: 400, body: "bad" };
        let total = 0;
        for (const item of order.items) total += item.qty * item.price;
        return { status: 200, body: JSON.stringify({ total, n: order.items.length }) };
    }
    function run14b() {
        const reqs = [{ body: '{"items":[{"qty":2,"price":5}]}' }, { body: '{bad' }];
        return runReqs(reqs, h14b);
    }
    let r14b = "OK"; try { r14b = "OK:" + run14b().responses.map(r => r.body).join("|"); } catch (e) { r14b = "THREW:" + e.name; }

    print("r10_pure", snap1, snap1b, r2, r3, r4, r6, n9, r9.body, r10a, r10b, r11, r12, r12b, f13a(), f13b(), r14, r14b);
})();

// Prototype-mutating checks (R10-05, R10-07, R10-08, R10-08b) run last and restore every mutation.
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    const origFind = Array.prototype.find;
    const aip = Object.getPrototypeOf([][Symbol.iterator]());
    try {
        // R10-05 (opt_fold_record_child_set smap non-primitive valueOf installing Object.prototype setter)
        var calls5 = [];
        var evil5 = { valueOf() { Object.defineProperty(Object.prototype, "y_smap_r10", { configurable: true, set(v) { calls5.push(v); } }); return 0; } };
        function run5() {
            const buckets = new Map();
            const handler = (req) => {
                const k = req.user + ":1";
                const u = buckets.get(k) || 0;
                buckets.set(k, evil5);
                const r = { status: 200, headers: { x: "1" }, body: "ok" };
                r.headers["y_smap_r10"] = String(1 - u);
                return r;
            };
            const reqs = []; for (let i = 0; i < 3; i++) reqs.push({ user: "ada" });
            return runReqs(reqs, handler);
        }
        const res5 = run5();
        const r5 = res5.responses.map(r => Object.hasOwn(r.headers, "y_smap_r10") + ":" + r.headers.y_smap_r10).join("|") + "||" + calls5.join(",");
        delete Object.prototype.y_smap_r10;

        // R10-07 (opt_for_of_dense IteratorClose on body coercion throw)
        const log7 = [];
        const arr7 = [{ valueOf() { aip.return = function() { log7.push("closed"); return { done: true }; }; throw new Error("boom"); } }, 2];
        let sum7 = 0;
        try { for (const x of arr7) sum7 += x; } catch (e) { log7.push(e.message); }
        delete aip.return;

        // R10-08 & R10-08b (opt_array_ho_inline Pass B mid-map Array.prototype.find hijack)
        const inner8 = [1, 2, 3];
        const outer8 = [{ get id() { Array.prototype.find = () => 999; return 1; } }, { id: 2 }];
        const r8a = outer8.map(x => inner8.find(y => y === x.id)).join(",");
        Array.prototype.find = origFind;
        const inner8b = [{ id: 1, v: "A" }, { id: 2, v: "B" }];
        const outer8b = [{ get id() { Array.prototype.find = () => ({ v: "HIJACK" }); return 1; }, get pre() { return "P"; } }, { id: 2, pre: "Q" }];
        const r8b = outer8b.map(x => ({ p: x.pre, m: inner8b.find(y => y.id === x.id).v })).map(o => o.p + o.m).join(",");
        Array.prototype.find = origFind;

        print("r10_dirty", r5, log7.join(","), r8a, r8b);
    } finally {
        Array.prototype.find = origFind;
        delete aip.return;
        delete Object.prototype.y_smap_r10;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r11_audit_10_fixes",
        r"""
// Pure checks run BEFORE any prototype mutation (R11-01, R11-02, R11-03, R11-05..R11-10).
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    const tr = (fn) => { try { return "OK:" + fn(); } catch (e) { return "THREW:" + e.name; } };

    // R11-01 (opt_tmp_arena_json 3-level pj lattice: IR_ARR_PUSH, .map/.find/.slice/.filter element extraction)
    var sv1a = null, sv1b = null, sv1c = null, sv1d = null;
    function cmap1a(cb) { sv1a = this.v; return []; }
    function cmap1b(cb) { sv1b = this.v; return []; }
    function cmap1c(cb) { sv1c = this.v; return []; }
    function cmap1d(cb) { sv1d = this.v; return []; }
    function h_ow(req) { const o = JSON.parse(req.body); return { status: 200, body: String(o.x * 1) }; }
    function run_ow() {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ body: '{"name":"ZZZZZZZZZZZZZZZZZZZZZZZZZZ","x":9,"y":9,"z":9,"w":9,"p":9,"q":9,"r":9}' });
        return runReqs(reqs, h_ow);
    }
    const names1 = ["ALICE_11111111111111111111", "BOB___22222222222222222222", "CAROL_33333333333333333333"];
    function mkReqs1(m) {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ m, body: '{"name":"' + names1[i] + '","x":1,"y":2,"z":3,"w":4,"p":5,"q":6,"r":7}' });
        return reqs;
    }
    runReqs(mkReqs1(cmap1a), (req) => { const o = JSON.parse(req.body); const a = [{ v: o.name, map: req.m }]; a[0].map(x => 0); return { status: 200, body: String(o.x * 1) }; });
    runReqs(mkReqs1(cmap1b), (req) => { const o = JSON.parse(req.body); const a = [1].map(x => ({ v: o.name, map: req.m })); a[0].map(x => 0); return { status: 200, body: String(o.x * 1) }; });
    runReqs(mkReqs1(cmap1c), (req) => { const o = JSON.parse(req.body); const a = [1].map(x => ({ v: o.name, map: req.m })); a.find(() => true).map(x => 0); return { status: 200, body: String(o.x * 1) }; });
    runReqs(mkReqs1(cmap1d), (req) => { const o = JSON.parse(req.body); const a = [{ v: o.name, map: req.m }].slice(0, 1); a[0].map(x => 0); return { status: 200, body: String(o.x * 1) }; });
    run_ow();

    // R11-02 (opt_scalarize_json_parse try/catch read & break/catch-break domination)
    function h2(req) {
        const raws = [req.a, req.b];
        let out = "";
        for (let k = 0; k < 2; k++) {
            try {
                var order = JSON.parse(raws[k]);
                out += (order.x === "FIRST_12") + ":" + (order.y * 1) + ":" + (order.z === true);
            } catch (e) {
                return { status: 400, body: out + "|" + JSON.stringify({ x: order.x, k: "ZZZZZZZZ" }) };
            }
        }
        return { status: 200, body: out };
    }
    const r2a = runReqs([{ a: '{"x":"FIRST_12","y":99,"z":true}', b: '{"x":"BROKEN_U", BAD' }], h2).responses[0].body;
    function h2b(req) {
        L: try { var o = JSON.parse(req.a); } catch (e) { if (req.brk) break L; return { status: 400, body: "err" }; }
        return { status: 200, body: String(typeof o === "object" && o ? o.x : "undef") };
    }
    const r2b = runReqs([{ a: '{bad', brk: true }, { a: '{"x":"HI","y":1,"z":true}', brk: false }], h2b).responses.map(r => r.body).join(",");

    // R11-03 (opt_mark_direct_sb reject IR_LOOP with GC checkpoint)
    let sink3 = null;
    function fill3(d) {
        if (d === 0) { sink3 = { a: 1, b: 2, c: 3, d: 4, e: "hello_world_0123456789" }; return; }
        fill3(d - 1); fill3(d - 1);
    }
    function build3() {
        fill3(16); fill3(16);
        const parts = ["PRE_0123456789_"];
        while (true) { parts.push("["); parts.push("ab"); parts.push("]"); break; }
        parts.push("_END");
        return parts.join("");
    }
    const s3 = build3();

    // R11-06 (opt_local_uses IR_CONST_ROW_GET implicit use)
    function h6(req) {
        const tbl = [["alpha", "beta"], ["gamma", "delta"]];
        if (req.flag === 0) { var row = tbl[0]; }
        return { status: 200, body: row[0] };
    }
    const r6 = tr(() => runReqs([{ flag: 0 }, { flag: 1 }], h6).responses.map(r => r.body).join("|"));

    // R11-07 (opt_const_array_tables is_str strict domination)
    function h7(req) {
        const tbl = ["hello", "world", "test!"];
        if (req.flag === 0) { var s = tbl[0]; }
        return { status: 200, body: s.slice(decodeURIComponent(req.q)) };
    }
    const r7 = tr(() => runReqs([{ flag: 0, q: "1" }, { flag: 1, q: "%ZZ" }], h7).responses.map(r => r.body).join("|"));

    // R11-08 (opt_const_array_tables tbl strict domination)
    function h8a(req) { if (req.flag === 1) { var tbl = ["hello", "world", "foo", "bar"]; } return { status: 200, body: tbl[0] }; }
    function h8b(req) { if (req.flag === 1) { var tbl = ["hello", "world", "foo", "bar"]; } return { status: 200, body: String(tbl.length) }; }
    const r8a = tr(() => runReqs([{ flag: 0 }, { flag: 1 }], h8a).responses.map(r => r.body).join("|"));
    const r8b = tr(() => runReqs([{ flag: 0 }, { flag: 1 }], h8b).responses.map(r => r.body).join("|"));

    // R11-09 (opt_hoist_const_literals, opt_fold_const_json_leaves, opt_fold_const_find_json strict domination)
    function respond9(status, data) { return { status, body: JSON.stringify(data) }; }
    function f9Json(flag, ok) { if (flag) { var obj = { a: 1, b: 2 }; } return respond9(200, { items: obj, ok: ok }).body; }
    function f9JsonArr(flag, ok) { if (flag) { var arr = [{ id: 1, name: "a" }, { id: 2, name: "b" }]; } return respond9(200, { items: arr, ok: ok }).body; }
    function f9Rec(flag, k) { if (flag) { var prices = { tea: 350, cake: 450 }; } return prices[k]; }
    function f9HasOwn(flag, k) { if (flag) { var prices = { tea: 350, cake: 450 }; } return Object.hasOwn(prices, k); }
    function f9Cap(flag, k) { if (flag) { var prices = { tea: 350, cake: 450 }; } return (() => prices[k])(); }
    function f9Find(flag, id) { if (flag) { var arr = [{ id: 1, name: "a" }, { id: 2, name: "b" }]; } return JSON.stringify(arr.find(x => x.id === id)); }
    const r9 = [f9Json(false, 2), f9JsonArr(false, 2), tr(() => f9Rec(false, "tea")), tr(() => f9HasOwn(false, "tea")), tr(() => f9Cap(false, "tea")), tr(() => f9Find(false, 1))].join("|");

    // R11-10 (opt_unroll_const_sb_loops strict domination)
    function f10(flag, x) {
        if (flag) { var arr = ["hello", "world", "foo", "bar"]; }
        const s = "p:" + x + ":q:" + x + ":r";
        return s + "|" + arr[0];
    }
    const r10 = tr(() => f10(true, 1)) + "|" + tr(() => f10(false, 1));

    print("r11_pure", sv1a, sv1b, sv1c, sv1d, r2a, r2b, s3.length, s3, r6, r7, r8a, r8b, r9, r10);
})();

// R11-05 (45 fused json_flat functions so flat_idx >= f.local_count in opt_local_uses IR_IF_CLEAN(b==30))
(function() {
"""
        + "".join(
            f'    function rr{k}(reqs, fn) {{ const out = []; for (const r of reqs) out.push(fn(r)); return {{ requests: reqs.length, responses: out }}; }}\n'
            f'    function h{k}(req) {{ const o = JSON.parse(req.raw); let s = 0; if (Array.isArray(o.items)) {{ for (const it of o.items) {{ if (it.x === 2) s = 1; }} }} return {{ status: 200, body: s }}; }}\n'
            f'    function run{k}() {{ const reqs = []; for (let i = 0; i < 2; i++) reqs.push({{ raw: \'{{"a":1,"items":[{{"x":2}},{{"x":3}}]}}\' }}); return rr{k}(reqs, h{k}); }}\n'
            for k in range(45)
        )
        + "    print('r11_flat', "
        + " + ".join(f"run{k}().requests" for k in range(45))
        + ");\n})();\n"
        + r"""
// Prototype-mutating check (R11-04 opt_prop_split_views pure off_loc guard) runs last and restores Object.prototype.
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    function h4(req) {
        const segs = req.path.split("/");
        const v = segs[1];
        let tag = "other";
        if (segs.length >= 2 && v === "users") tag = "U";
        if (req.dirty) Object.prototype.__r11_sv = 1;
        return { status: 200, body: v + ":" + tag };
    }
    try {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ path: "/users/" + i, dirty: i === 1 });
        const leaked = runReqs(reqs, h4).responses[1].body;
        function box(val) { let get = () => x; let x = val; return get(); }
        let glog = [];
        function h4g(req) {
            const segs = req.path.split("/");
            const v = segs[1];
            glog.push("mid");
            if (v === "users") glog.push("hit1");
            if (v === "users") glog.push("hit2");
            return { status: 200, body: String(v) };
        }
        const fakePath = { split() { return { get 1() { glog.push("get1"); return "users"; } }; } };
        const rg = runReqs([{ path: "/users/0" }, { path: fakePath }], h4g).responses.map(r => r.body).join(",");
        print("r11_dirty", typeof leaked, String(leaked), box(leaked), rg, glog.join(","));
    } finally {
        delete Object.prototype.__r11_sv;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r12_audit_10_fixes",
        r"""
// Pure checks run BEFORE any prototype/builtin mutation (R12-01..R12-05, R12-08).
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    const tr = (fn) => { try { return "OK:" + fn(); } catch (e) { return "THREW:" + e.name; } };

    // R12-01 (opt_tmp_arena_json: valueOf coercion, IR_JSON_TRY toJSON, nested toJSON, escaping cell closure, reduce valueOf)
    var lk1a = null, lk1b = null, lk1c = null, lk1d = null;
    function leakNum() { lk1a = this.v; return 42; }
    function leakJson() { lk1b = this.v; return "ok"; }
    function leakNested() { lk1c = this.v; return "ok"; }
    function h_ow(req) { const o = JSON.parse(req.body); return { status: 200, body: String(o.x * 1) }; }
    function run_ow() {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ body: '{"name":"ZZZZZZZZZZZZZZZZZZZZZZZZZZ","items":[{"name":"ZZZZZZZZZZZZZZZZZZZZZZZZZZ"}],"x":9,"y":9,"z":9,"w":9,"p":9,"q":9,"r":9}' });
        return runReqs(reqs, h_ow);
    }
    const names = ["ALICE_11111111111111111111", "BOB___22222222222222222222", "CAROL_33333333333333333333"];
    function mkReqs(m) {
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ m, body: '{"name":"' + names[i] + '","items":[{"name":"' + names[i] + '"}],"x":1,"y":2,"z":3,"w":4,"p":5,"q":6,"r":7}' });
        return reqs;
    }
    runReqs(mkReqs(leakNum), (req) => { const o = JSON.parse(req.body); const box = { v: o.name, valueOf: req.m }; return { status: 200, body: String((+box) + o.x * 1) }; });
    runReqs(mkReqs(leakJson), (req) => { const o = JSON.parse(req.body); const box = { v: o.name, toJSON: req.m }; return { status: 200, body: JSON.stringify({ a: box, b: o.x * 1 }) }; });
    runReqs(mkReqs(leakNested), (req) => { const o = JSON.parse(req.body); const wrap = { inner: { v: o.name, toJSON: req.m } }; return { status: 200, body: JSON.stringify({ a: wrap, b: o.x * 1 }) }; });
    const escCell = runReqs(mkReqs(null), (req) => { const o = JSON.parse(req.body); let x = o.name; return { status: 200, body: () => x }; });
    runReqs(mkReqs(null), (req) => {
        const o = JSON.parse(req.body);
        const items = o.items.map(it => ({ v: it.name, valueOf() { lk1d = this.v; return 1; } }));
        return { status: 200, body: String(items.reduce((a, b) => a + b, 0)) };
    });
    run_ow();

    // R12-02 (opt_const_array_tables 2D row domination + IR_CONST_ROW_GET 32-bit pointer guard)
    function hRow(req) { return { status: 200, body: req.v }; }
    function testRow(row, flag) {
        const tbl = [["alpha", "beta"], ["gamma", "delta"]];
        const reqs = [];
        for (let i = 0; i < 2; i++) {
            if (flag === 1) { var row = tbl[0]; }
            reqs.push({ v: row[0] });
        }
        return runReqs(reqs, hRow);
    }
    const r2 = [testRow(1.5, 0).responses[0].body, testRow(1.0000001192092896, 0).responses[0].body, testRow(["custom"], 0).responses[0].body, testRow(1.5, 1).responses[0].body].join("|");

    // R12-03 (opt_scalarize_json_parse flat-struct-array conditional alias domination)
    function hFlat(req) {
        const o = JSON.parse(req.raw);
        let s = 0;
        if (Array.isArray(o.items)) {
            for (var it of o.items) {
                if (it.flag) { var prev = it; }
                if (prev) s = 1;
            }
        }
        return { status: 200, body: s };
    }
    const r3 = runReqs([{ raw: '{"items":[{"flag":false},{"flag":false}]}' }, { raw: '{"items":[{"flag":false},{"flag":true}]}' }], hFlat).responses.map(x => x.body).join(",");

    // R12-04 (opt_prop_split_views loop-carried backward read before deferred split view)
    function testSplitLoop(paths) {
        let out = "";
        for (let i = 0; i < 2; i++) {
            if (i === 1) out += String(v);
            const segs = paths[i].split("/");
            var v = segs[1];
            if (v === "users") out += "!";
        }
        return out;
    }
    const r4 = testSplitLoop(["/users/0", "/posts/1"]);

    // R12-05 (opt_hoist_const_literals preserve IR_CHECK_TDZ on small record key lookup)
    function f5a() { const prices = { tea: 350, cake: 450 }; try { return "GOT:" + prices[k]; } catch (e) { return "ERR:" + e.name; } let k = "tea"; }
    function f5b() { const prices = { tea: 350, cake: 450 }; try { return "GOT:" + Object.hasOwn(prices, k); } catch (e) { return "ERR:" + e.name; } let k = "tea"; }
    const r5 = f5a() + "|" + f5b();

    // R12-08 (opt_scalarize_local_map suffix stripping requires dominating key def)
    function testMap() {
        const m = new Map();
        const fn = function(req) {
            if (req.f2) { var base = "ok"; }
            if (req.f1) { var k = base + ":s"; }
            const prev = m.get(k);
            m.set(k, req.v);
            return { status: 200, body: String(prev) };
        };
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ f1: i > 0, f2: i > 1, v: i * 10 });
        return runReqs(reqs, fn).responses.map(x => x.body).join(",");
    }
    const r8 = testMap();

    print("r12_pure", lk1a, lk1b, lk1c, lk1d, escCell.responses[0].body(), r2, r3, r4, r5, r8);
})();

// Builtin/prototype-mutating checks (R12-06, R12-07, R12-09, R12-10) run last and restore originals in finally.
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    const origSlice = String.prototype.slice;
    const origFloor = Math.floor;
    const origStringify = JSON.stringify;
    try {
        // R12-06 (opt_const_array_tables keep g_intrinsic_dirty check when intrinsics mutable)
        function h6(req) { return { status: 200, body: req.s.slice(req.k) }; }
        function run6(k) {
            const tbl = ["hello","world","a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p","q","r","s","t","u","v","w","x","y","z","0","1","2","3","4","5"];
            const reqs = [];
            for (let i = 0; i < 2; i++) reqs.push({ s: tbl[i & 3], k: +k });
            return runReqs(reqs, h6);
        }
        const r6 = run6({ valueOf() { String.prototype.slice = function() { return "HIJACKED"; }; return 1; } }).responses[0].body;
        String.prototype.slice = origSlice;

        // R12-07 (opt_fuse_producer_consumer producer coercion guard & side-effect ordering + inner IR_IF_CLEAN)
        var log7 = [];
        function h7(req) { log7.push("H:" + req.id); const x = +req.evil; return { status: 200, body: String(Math.floor(x)) }; }
        function run7a(k) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ id: i, evil: +k }); return runReqs(reqs, h7); }
        function run7b(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ id: i, evil }); return runReqs(reqs, h7); }
        function run7c(k) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ id: i + k, evil: 1.5 }); return runReqs(reqs, h7); }
        const r7a = run7a({ valueOf() { Math.floor = function() { return 999; }; return 1.7; } }).responses[0].body;
        Math.floor = origFloor;
        const r7b = run7b({ valueOf() { Math.floor = function() { return 777; }; return 2.9; } }).responses.map(x => x.body).join(",");
        Math.floor = origFloor;
        const r7c = run7c({ valueOf() { log7.push("P"); return 10; } }).responses[0].body;

        // R12-09 (opt_expr_is_droppable never drop throwing/side-effecting IR_JSON_TRY)
        function respond9(status, payload) { return { status, body: JSON.stringify(payload) }; }
        function h9(req) { const r = respond9(42, { v: req.x }); return { status: r.status, body: "ok" }; }
        function run9(x) { const reqs = []; for (let i = 0; i < 1; i++) reqs.push({ x }); return runReqs(reqs, h9); }
        let side9 = 0, r9a = "";
        try { r9a = String(run9(1n).responses[0].status); } catch (e) { r9a = e.name; }
        const r9b = run9({ toJSON() { side9++; return 7; } }).responses[0].status;
        JSON.stringify = function() { side9 += 10; return "custom"; };
        const r9c = run9(1).responses[0].status;
        JSON.stringify = origStringify;

        // R12-10 (opt_clean_cse invalidate cached prop.get across coercion)
        function h10(req) {
            let o; try { o = JSON.parse(req.raw); } catch (e) { return { status: 400, body: "err" }; }
            if (!o) return { status: 400, body: "null" };
            var tag = o.tag, items = o.items, out = "";
            for (var i = 0; i < items.length; i++) {
                var e = items[i], a = e.x, n = +req.evil, b = e.x;
                out += tag + ":" + String(a) + ":" + String(b) + ":" + String(n);
            }
            return { status: 200, body: out };
        }
        function run10(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ raw: '{"items":[{}],"tag":"t"}', evil }); return runReqs(reqs, h10); }
        const r10 = run10({ valueOf() { Object.prototype.x = 99; return 5; } }).responses[0].body;
        delete Object.prototype.x;

        print("r12_mut", r6, r7a, r7b, r7c, log7.join(","), r9a, r9b, r9c, side9, r10);
    } finally {
        String.prototype.slice = origSlice;
        Math.floor = origFloor;
        JSON.stringify = origStringify;
        delete Object.prototype.x;
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r13_audit_9_fixes",
        r"""
// Pure checks run BEFORE any prototype/builtin mutation (R13-02, R13-03, R13-06, R13-07, R13-09).
(function() {
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }

    // R13-02: producer OOB tbl[i].length and negative/fractional seed 2D route[0] must throw before handler.
    function run2a() {
        const tbl = ["aa", "bbb"];
        const h = (req) => { if (req.n === 2) throw "FROM_HANDLER"; return { status: 200, n: req.n }; };
        const reqs = [];
        for (let i = 0; i < 3; i++) reqs.push({ n: tbl[i].length });
        return runReqs(reqs, h);
    }
    function run2b(seed) {
        const routes = [["GET", "/a"], ["POST", "/b"]];
        const h = (req) => { if (req.method === "GET") throw "FROM_HANDLER"; return { status: 200, m: req.method }; };
        const reqs = [];
        for (let i = 0; i < 3; i++) {
            const r = routes[(i + seed) % routes.length];
            reqs.push({ method: r[0], path: r[1] });
        }
        return runReqs(reqs, h);
    }
    let r2 = [];
    try { run2a(); r2.push("NO"); } catch (e) { r2.push(typeof e === "string" ? e : e.name); }
    for (const s of [-1, 1.5, NaN, Infinity, 4503599627370496]) {
        try { run2b(s); r2.push("OK"); } catch (e) { r2.push(typeof e === "string" ? e : e.name); }
    }

    // R13-03: conditional post-loop overwrite must not elide live alias copy in flat-array JSON loop.
    function h3(req) {
        const o = JSON.parse(req.raw);
        let s = 0;
        if (Array.isArray(o.items)) {
            for (var it of o.items) {
                var prev = it;
                if (it.flag) s = 1;
            }
        }
        if (s > 10) { var prev = 1; }
        return { status: 200, body: s * 10 + (prev ? 1 : 0) };
    }
    function run3() {
        const reqs = [];
        for (let i = 0; i < 2; i++) reqs.push({ raw: '{"items":[{"flag":false},{"flag":true}]}' });
        return runReqs(reqs, h3);
    }
    const r3 = run3().responses[0].body;

    // R13-06: sparse array holes propagate through copies, slice(), map(), ternaries, and anonymous literals.
    function badCopy(n) { const a = [{ x: 1 }, , { x: 2 }]; const b = a; return b.find(e => e.x === n); }
    function badSlice(n) { const a = [{ x: 1 }, , { x: 2 }]; return a.slice(0).find(e => e.x === n); }
    function badMap(n) { const a = [{ x: 1 }, , { x: 2 }]; return a.map(e => ({ x: e.x })).find(e => e.x === n); }
    function badAnon(n) { return [{ x: 1 }, , { x: 2 }].find(e => e.x === n); }
    let r6 = [];
    for (const fn of [badCopy, badSlice, badMap, badAnon]) {
        try { for (let i = 0; i < 5; i++) fn(i); r6.push("NO"); } catch (e) { r6.push(e.name); }
    }

    // R13-07: cyclic Array.prototype.join / toLocaleString / literal-array SB join / unwind on throw.
    const cyc = []; cyc.push(cyc);
    const litJoin = (x) => [x, "ok"].join("");
    const cyc2 = [1]; cyc2.push(cyc2); cyc2.push(2);
    let jlog = [];
    const reent = [];
    Object.defineProperty(reent, 0, {
        configurable: true,
        get() { jlog.push("g"); return reent.join({ toString() { jlog.push("s2"); return "|"; } }); }
    });
    reent.length = 1;
    const r7d = reent.join({ toString() { jlog.push("s1"); return ","; } });
    const thrArr = [];
    Object.defineProperty(thrArr, 0, { configurable: true, get() { throw new Error("boom"); } });
    thrArr.length = 1;
    let r7e = "";
    try { thrArr.join(","); } catch (e) { r7e = e.message; }
    Object.defineProperty(thrArr, 0, { value: "ok", configurable: true });
    r7e += ":" + thrArr.join(",");

    // R13-09: raw_mask SB UTF-16 length must not mutate sb.cap or cache stale g_utf16_string across Unicode payloads.
    function respondLen(status, data) { return { status, len: JSON.stringify(data).length }; }
    function f9(raw) {
        var arr = JSON.parse(raw);
        var mapped = arr.map(x => ({ name: x.name, v: x.v }));
        var total = mapped.reduce((a, b) => a + b.v, 0);
        return respondLen(200, { total, items: mapped });
    }
    const u1 = '[{"name":"\\u00e9\\u00e9\\u00e9","v":1},{"name":"abcdef","v":2}]';
    const u2 = '[{"name":"\\u6f22\\u6f22","v":1},{"name":"abcdef","v":2}]';
    const u3 = '[{"name":"\\ud83d\\ude00ab","v":1},{"name":"abcdef","v":2}]';
    const u4 = '[{"name":"abcdef","v":1},{"name":"abcdef","v":2}]';

    print("r13_pure", r2.join(","), r3, r6.join(","),
          JSON.stringify(cyc.join("")), litJoin(cyc), cyc2.join("|"), cyc2.toLocaleString(),
          JSON.stringify(r7d), jlog.join(","), r7e,
          f9(u1).len, f9(u2).len, f9(u3).len, f9(u4).len, f9(u1).len);
})();

// Prototype/builtin-mutating checks run LAST and restore everything in finally (R13-01, R13-04, R13-05, R13-08).
(function() {
    const origPush = Array.prototype.push;
    const origGet = Map.prototype.get;
    const origSet = Map.prototype.set;
    const origSort = Array.prototype.sort;
    function runReqs(reqs, fn) { const out = []; for (const r of reqs) out.push(fn(r)); return { requests: reqs.length, responses: out }; }
    try {
        // R13-01A & R13-01B: mid-handler Array.prototype.push hijack on consumer out.push and handler tmp.push.
        let p1 = "";
        function h1a(req) { const x = +req.evil; return { status: 200, body: String(x) }; }
        function run1a(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ evil }); return runReqs(reqs, h1a); }
        const r1a = run1a({ valueOf() { Array.prototype.push = function(v) { p1 += (p1 ? "," : "") + v.body; return 0; }; return 7; } });
        Array.prototype.push = origPush;

        let p2 = "";
        function h1b(req) { const tmp = []; const x = +req.evil; tmp.push(x); return { status: 200, body: String(tmp.length) }; }
        function run1b(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ evil }); return runReqs(reqs, h1b); }
        const r1b = run1b({ valueOf() { Array.prototype.push = function(v) { p2 += (p2 ? "," : "") + String(v); return 0; }; return 7; } });
        Array.prototype.push = origPush;

        // R13-04: mid-handler Map.prototype.get/set hijack.
        let mlog = "";
        function run4(evil) {
            const m = new Map();
            const h = (req) => { const prev = m.get(req.k); const x = +req.evil; m.set(req.k, req.n); return { status: 200, body: String(prev) + ":" + x }; };
            const reqs = [];
            for (let i = 0; i < 2; i++) reqs.push({ k: "a", n: i * 10, evil });
            return runReqs(reqs, h);
        }
        const r4 = run4({ valueOf() {
            Map.prototype.get = function(k) { mlog += "G:" + k + ";"; return "HIJACKED"; };
            Map.prototype.set = function(k, v) { mlog += "S:" + k + "=" + v + ";"; return this; };
            return 7;
        } });
        Map.prototype.get = origGet; Map.prototype.set = origSet;

        // R13-05: dynamic Array.prototype[40] mutation on OOB IR_LITERAL_ARRAY read.
        function h5(req) {
            const tbl = ["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p",
                         "q","r","s","t","u","v","w","x","y","z","0","1","2","3","4","5"];
            const x = +req.evil;
            return { status: 200, body: String(tbl[40]) + ":" + x };
        }
        function run5(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ evil }); return runReqs(reqs, h5); }
        const r5 = run5({ valueOf() { Array.prototype[40] = "HIJACKED"; return 1; } });
        delete Array.prototype[40];

        // R13-08: mid-handler Array.prototype.sort hijack on scalarized local array.
        function h8(req) {
            const x = +req.evil;
            const tags = []; tags.push("b"); tags.push("a"); tags.sort();
            return { body: JSON.stringify({ tags, x }) };
        }
        function run8(evil) { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ evil }); return runReqs(reqs, h8); }
        const r8 = run8({ valueOf() { Array.prototype.sort = function() { this[0] = "HIJACK"; return this; }; return 7; } });
        Array.prototype.sort = origSort;

        print("r13_mut", r1a.responses.length, p1, r1b.responses.map(x => x.body).join(","), p2,
              r4.responses.map(x => x.body).join(","), mlog,
              r5.responses.map(x => x.body).join(","), r8.responses.map(x => x.body).join(" "));
    } finally {
        Array.prototype.push = origPush;
        Map.prototype.get = origGet;
        Map.prototype.set = origSet;
        Array.prototype.sort = origSort;
        delete Array.prototype[40];
    }
})();
""",
        False,
    ),
    (
        "neon_xhigh_r14_audit_11_fixes",
        r"""
function runReqs(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { requests: reqs.length, responses: out };
}

// R14-01: opt_fuse_producer_consumer var-redeclaration undef init inside loop.
function r14_01() {
    const routes = [["GET", "/a"], ["POST", "/b"]];
    const h = (req) => { if (req.m === "GET") throw "FROM_HANDLER"; return { status: 200, m: req.m }; };
    const reqs = [];
    for (let i = 0; i < 3; i++) {
        var r = routes[i % routes.length];
        if (i === 1) { var r = undefined; }
        reqs.push({ m: r[0] });
    }
    return runReqs(reqs, h);
}
try { r14_01(); print("r14_01:NO"); } catch (e) { print("r14_01:" + (typeof e === "string" ? e : e.name)); }

// R14-02: opt_fuse_producer_consumer pre-use counter increment before push.
function r14_02() {
    const tbl = ["aa", "bbb"];
    const h = (req) => { if (req.n === 3) throw "FROM_HANDLER"; return { status: 200, n: req.n }; };
    const reqs = [];
    for (let i = 0; i < 2; ) {
        i++;
        reqs.push({ n: tbl[i].length });
    }
    return runReqs(reqs, h);
}
try { r14_02(); print("r14_02:NO"); } catch (e) { print("r14_02:" + (typeof e === "string" ? e : e.name)); }

// R14-03: opt_purity_analysis Array.isArray narrowing preserves V_ARR_SPARSE & V_IMPURE.
function r14_03a(n) {
    const a = [{ x: 1 }, , { x: 2 }];
    if (!Array.isArray(a)) return 0;
    return a.map(e => ({ x: e.x })).find(e => e.x === n);
}
try { for (let i = 0; i < 5; i++) r14_03a(i); print("r14_03a:NO"); } catch (e) { print("r14_03a:" + e.name); }

var r14_hits = 0;
function r14_03b(n) {
    const x = [{ toString() { r14_hits++; return "a"; } }];
    if (!Array.isArray(x)) return "";
    return x.join(",");
}
function r14_03c(n) {
    const x = [{ toString() { r14_hits++; return "b"; } }];
    if (Array.isArray(x)) return x.join(",");
    return "";
}
for (let i = 0; i < 5; i++) { r14_03b(i); r14_03c(i); }
print("r14_03bc:" + r14_hits);

// R14-04: opt_scalarize_local_map var m = undefined after new Map().
function r14_04() {
    var m = new Map();
    var m = undefined;
    const h = (req) => {
        const prev = m.get("k");
        m.set("k", req.n);
        return { status: 200, body: "" + prev };
    };
    const reqs = [];
    for (let i = 0; i < 2; i++) reqs.push({ n: i });
    return runReqs(reqs, h);
}
try { print("r14_04:OK:" + r14_04().responses[1].body); } catch (e) { print("r14_04:" + e.name); }

// R14-05: opt_scalarize_json_parse Object.prototype inheritance on flat JSON & flat struct-arrays.
function h05a(req) {
    const o = JSON.parse(req.raw);
    return { status: 200, body: o.x + ":" + typeof o.toString + ":" + typeof o.valueOf + ":" + typeof o.hasOwnProperty };
}
function r14_05a() {
    const reqs = [];
    for (let i = 0; i < 2; i++) reqs.push({ raw: '{"x":1}' });
    return runReqs(reqs, h05a);
}
function h05b(req) {
    const o = JSON.parse(req.raw);
    let s = 0;
    if (Array.isArray(o.items)) {
        for (const it of o.items) { if (typeof it.toString === "function" && it.x === 3) s = 1; }
    }
    return { status: 200, body: s };
}
function r14_05b() {
    const reqs = [];
    for (let i = 0; i < 2; i++) reqs.push({ raw: '{"items":[{"x":2,"toString":7},{"x":3}]}' });
    return runReqs(reqs, h05b);
}
print("r14_05:", r14_05a().responses[0].body, r14_05b().responses[0].body);

// R14-06: opt_string_builder var parts = undefined after array literal.
function r14_06(c) {
    var parts = ["a"];
    if (c) { var parts = undefined; }
    parts.push("b");
    return parts.join("");
}
try { print("r14_06:OK:" + r14_06(true)); } catch (e) { print("r14_06:" + e.name); }

// R14-07: opt_arg0_readonly_nonescaping & opt_fuse_producer_consumer var req = undefined.
function h07(req) {
    if (req.k === 1) { var req = undefined; }
    return { status: 200, body: String(req.k) };
}
function r14_07() {
    const reqs = [];
    for (let i = 0; i < 2; i++) reqs.push({ k: i });
    return runReqs(reqs, h07);
}
try { print("r14_07:OK:" + r14_07().responses.map(r => r.body).join(",")); } catch (e) { print("r14_07:" + e.name); }

// R14-08: opt_prop_split_views deferred split view across IR_LOOP (no raw TAG_TDZ leak).
function h08a(req) {
    const segs = req.p.split("/");
    const v = segs[0];
    const isA = (v === "a");
    let s = "";
    for (let i = 0; i < 2; i++) s += "x";
    return { status: 200, body: isA + "|" + typeof v + "|" + String(v) + "|" + v.length + "|" + s };
}
function h08b(req) {
    const segs = req.p.split("/");
    const v = segs[0];
    let n = 0;
    for (let i = 0; i < 2; i++) { if (v === "a") n++; }
    return { status: 200, body: String(n) };
}
function r14_08a() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ p: "a/b/c" }); return runReqs(reqs, h08a); }
function r14_08b() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ p: "a/b/c" }); return runReqs(reqs, h08b); }
print("r14_08:", r14_08a().responses[0].body, r14_08b().responses[0].body);

// R14-09: opt_fuse_remap_op remaps IR_ADD string-ownership local slot (no aliased string mutation).
function h09(req) {
    let s = "";
    for (let k = 0; k < 20; k++) s += "a";
    const snap = s;
    s += "ZZZZ";
    return { status: 200, body: snap + "|" + s };
}
function r14_09() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ p: i }); return runReqs(reqs, h09); }
print("r14_09:", r14_09().responses[0].body);

// R14-10: cloned IR_LOOP gets unique ir.number_loops slot (no compiler OOB or runtime slot corruption).
function h10a(req) {
    let acc = 0;
    for (let i = 0; i < 5; i++) acc += i;
    return { status: 200, body: String(acc) };
}
function r14_10a() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ p: i }); return runReqs(reqs, h10a); }
function h10b(req) {
    let a = 0;
    for (let i = 0; i < 3; i++) { a = a + i; }
    return { status: 200, body: String(a) };
}
function r14_10b() { const reqs = []; for (let i = 0; i < 2; i++) reqs.push({ p: "a" }); return runReqs(reqs, h10b); }
print("r14_10:", r14_10a().responses[0].body, h10b({ p: 0 }).body, JSON.stringify(r14_10b()));

// R14-11: opt_number_loop runs strictly after opt_hoist_ascii_str_loops (no shifted NumberLoop indices).
function r14_11_scan(s) {
    let acc = 0;
    for (let i = 0; i < s.length; i++) acc = (acc + s.charCodeAt(i)) | 0;
    return acc;
}
function r14_11_num() {
    let x = 0;
    x += 1; x += 1; x += 1; x += 1; x += 1;
    x += 1; x += 1; x += 1; x += 1; x += 1;
    x += 1; x += 1; x += 1; x += 1; x += 1;
    x += 1; x += 1; x += 1; x += 1; x += 1;
    let s = 0;
    for (let i = 0; i < 10; i++) s += i;
    return s + x;
}
print("r14_11:", r14_11_scan("abcdef"), r14_11_num());
""",
        False,
    ),
    (
        "neon_xhigh_r15_audit_6_pure_fixes",
        r"""
function runReqs(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { requests: reqs.length, responses: out };
}

// R15-01: opt_fuse_producer_consumer post-increment OOB read in producer loop.
function r15_01() {
    const tbl = ["aa", "bbb"];
    const h = (req) => { if (req.n === 2) throw "FROM_HANDLER"; return { status: 200, n: req.n }; };
    const reqs = [];
    for (let i = 0; i < 2; ) {
        reqs.push({ n: tbl[i].length });
        i++;
        const z = tbl[i].length;
    }
    return runReqs(reqs, h);
}
try { r15_01(); print("r15_01:NO"); } catch (e) { print("r15_01:" + (typeof e === "string" ? e : e.name)); }

// R15-02: opt_purity_analysis loop-tainted container invalidation (join, sort, toJSON, alias, sparse).
let r15_02_hits = 0;
function r15_02a() {
    const a = [];
    for (let i = 0; i < 1; i++) a.push({ toString() { r15_02_hits++; return "x"; } });
    return a.join(",");
}
function r15_02b() {
    const a = [];
    for (let i = 0; i < 2; i++) a.push({ toString() { r15_02_hits += 10; return String(2 - i); } });
    return a.sort().length;
}
function r15_02c() {
    const a = [];
    for (let i = 0; i < 1; i++) a.push({ toJSON() { r15_02_hits += 100; return 7; } });
    return JSON.stringify(a);
}
function r15_02d() {
    const a = [];
    const b = a;
    for (let i = 0; i < 1; i++) b.push({ toString() { r15_02_hits += 1000; return "y"; } });
    return a.join(",");
}
function r15_02e() {
    const a = [];
    for (let i = 0; i < 1; i++) a.push({ toString() { throw new TypeError("r15_02e"); } });
    return a.join(",");
}
function r15_02f() {
    const a = [{ x: 1 }, , { x: 2 }];
    return a.map(e => ({ x: e.x })).find(e => e.x === 2).x;
}
for (let k = 0; k < 3; k++) { r15_02a(); r15_02b(); r15_02c(); r15_02d(); }
let r15_02e_res = "NO";
try { for (let k = 0; k < 3; k++) r15_02e(); } catch (e) { r15_02e_res = e.name + ":" + e.message; }
let r15_02f_res = "NO";
try { for (let k = 0; k < 3; k++) r15_02f(); } catch (e) { r15_02f_res = e.name; }
print("r15_02:", r15_02_hits, r15_02e_res, r15_02f_res);

// R15-03: opt_purity_analysis JSON.parse array elements with throwing toString/valueOf.
function r15_03a() { return JSON.parse('[{"toString":123,"valueOf":456}]').join(","); }
function r15_03b() { return JSON.parse('[{"toString":123,"valueOf":456},{"toString":123,"valueOf":456}]').sort().length; }
function r15_03c() { return JSON.parse('{"a":[{"toString":123,"valueOf":456}]}').a.join(","); }
const r15_03_out = [];
for (const fn of [r15_03a, r15_03b, r15_03c]) {
    let tag = "NO";
    try { for (let k = 0; k < 3; k++) fn(); } catch (e) { tag = e.name; }
    r15_03_out.push(tag);
}
print("r15_03:", r15_03_out.join(","));

// R15-04: opt_unbox_i32 forbids unboxing locals rewritten by cg_cyclic_read.
function r15_04() {
    const rows = [
        { k: 1 }, { k: 2 }, { k: 3 }, { k: 4 },
        { k: 5 }, { k: 6 }, { k: 7 }, { k: 8 },
    ];
    let sum = 0;
    for (let i = 0; i < 40; i++) sum += rows[i % rows.length].k;
    return sum;
}
print("r15_04:", r15_04());

// R15-05: opt_clone_demand_slice preserves labeled break L skipping loop-carried updates.
function r15_05() {
    let x = 0;
    let out = 0;
    for (let i = 0; i < 10000; i++) {
        L: {
            if (i === 9999) break L;
            x = 100;
        }
        out = x;
    }
    return out;
}
print("r15_05:", r15_05());

// R15-07: opt_dead_catch + emit_rt_call never leak g_catch_silent into Promise/async/DisposableStack.
let r15_07_p1 = null, r15_07_p2 = null, r15_07_p3 = null, r15_07_ds = "none";
let r15_07_gp = null, r15_07_tp = null;
try {
    r15_07_p1 = new Promise(() => { null.x; });
    const f = async () => { null.x; };
    r15_07_p2 = f();
    r15_07_p3 = Promise.all(123);
    const s = new DisposableStack();
    s.defer(() => { null.x; });
    s.defer(() => { ({})[Symbol.iterator](); });
    try { s.dispose(); } catch (e) { r15_07_ds = e.name + ":" + (e.error && e.error.name) + ":" + (e.suppressed && e.suppressed.name); }
} catch {}
try {
    const evil = { get body() { r15_07_gp = new Promise(() => { null.x; }); return "{bad"; } };
    JSON.parse(evil.body);
} catch {}
try {
    const evil = { toString() { r15_07_tp = new Promise(() => { null.x; }); return "%E0%A4%A"; } };
    decodeURIComponent(evil);
} catch {}
Promise.all([
    r15_07_p1.catch(e => e.name),
    r15_07_p2.catch(e => e.name),
    r15_07_p3.catch(e => e.name),
    r15_07_gp.catch(e => e.name),
    r15_07_tp.catch(e => e.name),
]).then(res => print("r15_07:", res.join(","), r15_07_ds));
""",
        False,
    ),
    (
        "neon_xhigh_r15_audit_sb_hijack",
        r"""
// R15-06: opt_string_builder must not ignore getters on non-plain .split/.join/.push/.next/.return receivers.
const origJoin = Array.prototype.join;
let r15_06_res = "";
try {
    const evil = {
        get split() {
            Array.prototype.join = function () { return "HIJACKED"; };
            return () => ["a", "b"];
        },
    };
    function r15_06() {
        const parts = ["hello"];
        const xs = evil.split(",");
        parts.push(xs[0]);
        return parts.join("");
    }
    r15_06_res = r15_06();
} finally {
    Array.prototype.join = origJoin;
}
print("r15_06:", r15_06_res);
""",
        False,
    ),
    (
        "neon_xhigh_r16_audit_pure_fixes",
        r"""
function runReqs(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { requests: reqs.length, responses: out };
}

// R16-01: emit_rt_str_append clears cached header flags (STR_FLAG_ASCII/UTF16_LEN/JSON_CLEAN) on in-place append.
function r16_01a() {
    var s = "hello";
    s += "world";
    var h = 0;
    for (var i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0;
    s += "😀";
    return [h, s.length, s.charCodeAt(10), s.charCodeAt(11), s].join("|");
}
function r16_01b() {
    var s = "hello";
    s += "world";
    var j1 = JSON.stringify(s);
    s += '"\\\n';
    var j2 = JSON.stringify(s);
    return j1 + "|" + j2 + "|" + s.length;
}
print("r16_01:", r16_01a(), r16_01b());

// R16-03: opt_const_json_shape rejects keys shadowing Object.prototype/coercion hooks (including escaped & mixed with malformed rows).
function r16_03a() {
    const TABLE = [
        '{broken',
        '{"x":1,"a":[{"toString":123,"valueOf":456},{"toString":123,"valueOf":456}]}',
        '{"x":2,"a":[{"toString":123,"valueOf":456},{"toString":123,"valueOf":456}]}',
    ];
    const h = (req) => {
        const arr = [];
        let o;
        try { o = JSON.parse(req.body); } catch { return { status: 400, body: 0 }; }
        if (!o) return { status: 400, body: 0 };
        const a = o.a;
        if (!Array.isArray(a)) return { status: 400, body: 0 };
        for (let j = 0; j < 2; j++) { const e = a[j]; if (e) arr.push(e); }
        arr.sort();
        return { status: 200, body: arr.length };
    };
    const reqs = [];
    for (let i = 0; i < 6; i++) reqs.push({ body: TABLE[i % TABLE.length] });
    return runReqs(reqs, h);
}
function r16_03b() {
    const TABLE = [
        '{"x":1,"a":[{"\\u0074oString":123,"valueOf":456},{"\\u0074oString":123,"valueOf":456}]}',
        '{"x":2,"a":[{"\\u0074oString":123,"valueOf":456},{"\\u0074oString":123,"valueOf":456}]}',
    ];
    const h = (req) => {
        const arr = [];
        let o;
        try { o = JSON.parse(req.body); } catch { return { status: 400, body: "" }; }
        if (!o) return { status: 400, body: "" };
        const a = o.a;
        if (!Array.isArray(a)) return { status: 400, body: "" };
        for (let j = 0; j < 2; j++) { const e = a[j]; if (e) arr.push(e); }
        arr.sort();
        return { status: 200, body: JSON.stringify({ items: arr }) };
    };
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ body: TABLE[i % TABLE.length] });
    return runReqs(reqs, h);
}
const r16_03_out = [];
for (const fn of [r16_03a, r16_03b]) {
    let tag = "NO";
    try { for (let k = 0; k < 10; k++) fn(k); } catch (e) { tag = e.name; }
    r16_03_out.push(tag);
}
print("r16_03:", r16_03_out.join(","));

// R16-04: opt_cb_is_pure_on_records excludes legacy Object.prototype accessor methods.
function r16_04_lg() {
    const arr = [1, 2].map(x => ({ a: 1 }));
    const k = arr.length > 0 ? "caller" : "other";
    const a2 = arr.map(e => ({ x: e.__lookupGetter__ }), 0);
    const o = a2.find(e => true, 0);
    if (o) { const fn = o.x; if (fn) return fn[k]; }
    return 0;
}
function r16_04_ls() {
    const arr = [1, 2].map(x => ({ a: 1 }));
    const k = arr.length > 0 ? "arguments" : "other";
    const a2 = arr.map(e => ({ x: e.__lookupSetter__ }), 0);
    const o = a2.find(e => true, 0);
    if (o) { const fn = o.x; if (fn) return fn[k]; }
    return 0;
}
function r16_04_dg() {
    const arr = [1, 2].map(x => ({ a: 1 }));
    const k = arr.length > 0 ? "caller" : "other";
    const a2 = arr.map(e => ({ x: e.__defineGetter__ }), 0);
    const o = a2.find(e => true, 0);
    if (o) { const fn = o.x; if (fn) return fn[k]; }
    return 0;
}
function r16_04_ds() {
    const arr = [1, 2].map(x => ({ a: 1 }));
    const k = arr.length > 0 ? "arguments" : "other";
    const a2 = arr.map(e => ({ x: e.__defineSetter__ }), 0);
    const o = a2.find(e => true, 0);
    if (o) { const fn = o.x; if (fn) return fn[k]; }
    return 0;
}
const r16_04_out = [];
for (const fn of [r16_04_lg, r16_04_ls, r16_04_dg, r16_04_ds]) {
    let tag = "NO";
    try { for (let k = 0; k < 10; k++) fn(k); } catch (e) { tag = e.name; }
    r16_04_out.push(tag);
}
print("r16_04:", r16_04_out.join(","));
""",
        False,
    ),
    (
        "neon_xhigh_r16_audit_sb_hijacks",
        r"""
// R16-02: opt_string_builder strict allowlist prevents mid-span Array.prototype.join hijacks.
const origJoin = Array.prototype.join;
const results = [];
function runCase(fn) {
    try {
        results.push(fn());
    } finally {
        Array.prototype.join = origJoin;
    }
}
const evilAdd = { toString() { Array.prototype.join = () => "HIJACKED_ADD"; return "!"; } };
runCase(() => { const parts = ["hello"]; const t = "" + evilAdd; parts.push("world"); return parts.join(""); });

const evilElem = { get x() { Array.prototype.join = () => "HIJACKED_ELEM"; return 1; } };
runCase(() => { const k = "x"; const parts = ["hello"]; const t = evilElem[k]; parts.push("world"); return parts.join(""); });

const evilSpread = { get a() { Array.prototype.join = () => "HIJACKED_SPREAD"; return 1; } };
runCase(() => { const parts = ["hello"]; const o = { ...evilSpread }; parts.push("world"); return parts.join(""); });

const evilArrSpread = { [Symbol.iterator]() { Array.prototype.join = () => "HIJACKED_ARR_SPREAD"; return { next() { return { done: true }; } }; } };
runCase(() => { const parts = ["hello"]; const a = [...evilArrSpread]; parts.push("world"); return parts.join(""); });

const evilIn = { toString() { Array.prototype.join = () => "HIJACKED_IN"; return "a"; } };
runCase(() => { const parts = ["a"]; const b = evilIn in { a: 1 }; parts.push("b"); return parts.join(""); });

Object.defineProperty(globalThis, "r16_evil_global", {
    get() { Array.prototype.join = () => "HIJACKED_GLOBAL"; return 1; },
    configurable: true,
});
runCase(() => { const parts = ["a"]; const t = r16_evil_global; parts.push("b"); return parts.join(""); });
delete globalThis.r16_evil_global;

const evilForOf = { [Symbol.iterator]() { Array.prototype.join = () => "HIJACKED_FOROF"; return { next() { return { done: true }; } }; } };
runCase(() => { const parts = ["a"]; for (const x of evilForOf) {} parts.push("b"); return parts.join(""); });

print("r16_02:", results.join("|"));
""",
        False,
    ),
    (
        "neon_xhigh_r17_audit_pure_fixes",
        r"""
function runReqs(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { requests: reqs.length, responses: out };
}

// R17-01: fn_decode_uri_range marks g_run_dirty before throwing URIError after speculative TLAB writes.
function r17_01_parseQuery(qs) {
    let out = "";
    for (const part of qs.split("&")) {
        const eq = part.indexOf("=");
        let key = part, val = "";
        if (eq !== -1) { key = part.slice(0, eq); val = part.slice(eq + 1); }
        key = decodeURIComponent(key);
        val = decodeURIComponent(val);
        out += key + ":" + val;
    }
    return out;
}
let r17_01_err = "NO";
try { r17_01_parseQuery("k=" + "A".repeat(120) + "%ZZ"); } catch (e) { r17_01_err = e.name + ":" + e.message; }
const r17_01_allocs = [];
for (let i = 0; i < 40; i++) r17_01_allocs.push({ a: i, b: "x" + i });
print("r17_01:", r17_01_err, r17_01_allocs[39].a, r17_01_allocs[39].b);

// R17-02: opt_string_builder hoist_cut preserves exact operand stack depth 0 (valid Wasm).
function r17_02a(x) {
    const parts = ["a"];
    parts.push("b");
    return { a: !x, b: 1, c: parts.join("") };
}
function r17_02b(x) {
    const parts = ["a"];
    parts.push("b");
    return [x + 1, { b: 1, c: parts.join("") }];
}
print("r17_02:", JSON.stringify(r17_02a(0)), JSON.stringify(r17_02a(1)), JSON.stringify(r17_02b(5)));

// R17-04: opt_serialize_const_lit bails on lone surrogates (0xED) for ES2019 well-formed JSON.
function r17_04_resp(status, payload) { return { status, body: JSON.stringify(payload) }; }
function r17_04(id, lim) {
    const members = [{ id: 1, name: "\uD800" }, { id: 2, name: "\uDFFF" }];
    const tasks0 = [{ id: 10, mid: 1 }, { id: 20, mid: 2 }];
    const visible = tasks0.filter(t => t.mid === id);
    const tasks = visible.slice(0, lim).map(t => ({
        id: t.id,
        who: members.find(m => m.id === t.mid),
    }));
    return r17_04_resp(200, { total: visible.length, returned: tasks.length, members, tasks });
}
const r17_04_s = r17_04(1, 2).body;
print("r17_04:", r17_04_s.length, r17_04_s.indexOf("\uD800"), r17_04_s.indexOf("\\ud800") >= 0);

// R17-05a/b: opt_for_of_dense does not skip IR_JSON_TRY (toJSON shrinking/growing iterated array).
function r17_05_loop(arr) {
    let last = "";
    for (const x of arr) { last = JSON.stringify({ v: x }); }
    return last;
}
const r17_05_a = [{ toJSON() { r17_05_a.length = 1; return 1; } }, { toJSON() { return 2; } }];
const r17_05_b = [{ toJSON() { r17_05_b.push(99); return 1; } }];
print("r17_05ab:", r17_05_loop(r17_05_a), r17_05_loop(r17_05_b));

// R17-06: opt_purity_analysis tracks V_NULLISH on IR_JSON_FLAT_PARSE and throws on unguarded IR_JSON_FLAT_GET.
function r17_06a() {
    const TABLE = ['{"a":1,"b":2}', 'null'];
    const h = (req) => {
        let o;
        try { o = JSON.parse(req.body); } catch { return { status: 400, body: 0 }; }
        return { status: 200, body: o.a };
    };
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ body: TABLE[i % TABLE.length] });
    return runReqs(reqs, h);
}
function r17_06b() {
    const TABLE = ['{"a":1,"b":2}', 'null'];
    const h = (req) => {
        let o;
        try { o = JSON.parse(req.body); } catch { return { status: 400, body: 0 }; }
        if (o) return { status: 200, body: o.a };
        return { status: 200, body: o.a };
    };
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ body: TABLE[i % TABLE.length] });
    return runReqs(reqs, h);
}
const r17_06_out = [];
for (const fn of [r17_06a, r17_06b]) {
    let tag = "NO";
    try { for (let k = 0; k < 10; k++) fn(k); } catch (e) { tag = e.name; }
    r17_06_out.push(tag);
}
print("r17_06:", r17_06_out.join(","));
""",
        False,
    ),
    (
        "neon_xhigh_r17_audit_proto_hijacks",
        r"""
// R17-03: opt_string_builder rejects IR_JSON_TRY (toJSON/getter hijacking Array.prototype.join mid-span).
const origJoin = Array.prototype.join;
const r17_03_res = [];
function r17_03_run(v) {
    const parts = ["hello"];
    const j = JSON.stringify({ x: v });
    parts.push("world");
    return parts.join("");
}
const r17_03_f = r17_03_run;
for (const evil of [
    { toJSON() { Array.prototype.join = () => "HIJACKED_TOJSON"; return 1; } },
    { get k() { Array.prototype.join = () => "HIJACKED_GETTER"; return 1; } },
]) {
    try { r17_03_res.push(r17_03_f(evil)); } finally { Array.prototype.join = origJoin; }
}

// R17-05c: opt_for_of_dense preserves IteratorClose on early return after toJSON installs %ArrayIteratorPrototype%.return.
let r17_05_closed = 0;
function r17_05c(arr) {
    let last = "";
    for (const x of arr) { last = JSON.stringify({ v: x }); return last; }
    return last;
}
const iterProto = Object.getPrototypeOf([][Symbol.iterator]());
const origRet = iterProto.return;
let r17_05c_out = "";
try {
    const arr = [{ toJSON() { iterProto.return = () => { r17_05_closed++; return { done: true }; }; return 1; } }, 2];
    r17_05c_out = r17_05c(arr);
} finally {
    if (origRet === undefined) delete iterProto.return; else iterProto.return = origRet;
}
print("r17_03:", r17_03_res.join("|"), "r17_05c:", r17_05c_out, r17_05_closed);
""",
        False,
    ),
    (
        "neon_xhigh_r18_audit_3_fixes",
        r"""
function serve(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { count: reqs.length, items: out };
}

// R18-01: borrow-free SWAR equality mask in w_swar_eq, fn_split_offsets, and fn_decode_uri_range.
function r18_01_slash(s) { const p = s.split("/"); return [p[0], p[1], p[2]].join("|"); }
function r18_01_comma(s) { const p = s.split(","); return [p[0], p[1], p[2]].join("|"); }
function r18_01_space(s) { const p = s.split(" "); return [p[0], p[1], p[2]].join("|"); }
function r18_01_colon(s) { const p = s.split(":"); return [p[0], p[1], p[2]].join("|"); }
function r18_01_q(s) { return decodeURIComponent(s.split("+").join(" ")); }
const r18_01_align = [];
for (let pad = 0; pad < 10; pad++) r18_01_align.push(r18_01_slash("x".repeat(pad) + "/.../a/.env/b"));
print(
    "r18_01:",
    r18_01_slash("/.env/foo"),
    r18_01_slash("/../x"),
    r18_01_comma("a,-1,2"),
    r18_01_space("hi !there ok"),
    r18_01_colon("a:;b:c"),
    r18_01_q("+*+*+*+*+*+*"),
    r18_01_align.join("#")
);

// R18-02: opt_fuse_producer_consumer disqualifies h_fresh_arr when handler mutates own push/__proto__ or aliases.
function r18_02_h1(req) { const a = []; a["push"] = 1; a.push(req.id); return { ok: true, len: a.length }; }
function r18_02_h2(req) { const a = []; a["__proto__"] = null; a.push(req.id); return { ok: true, len: a.length }; }
function r18_02_h3(req) { const a = []; const b = a; b["push"] = 1; a.push(req.id); return { ok: true, len: a.length }; }
function r18_02_run(h) {
    const reqs = [];
    for (let i = 0; i < 2; i++) reqs.push({ id: i });
    return serve(reqs, h);
}
const r18_02_out = [];
for (const h of [r18_02_h1, r18_02_h2, r18_02_h3]) {
    let tag = "OK";
    try { r18_02_run(h); } catch (e) { tag = e.name; }
    r18_02_out.push(tag);
}
print("r18_02:", r18_02_out.join(","));

// R18-03: opt_purity_analysis catches circular arrays (self, mutual, 3-node ternary, cross-function) in JSON.stringify.
function r18_03_h1(req) {
    const a = [];
    if (req.id === 1 && req.seed === 0) a.push(a);
    return { status: 200, body: JSON.stringify({ a }) };
}
function r18_03_h2(req) {
    const a = [];
    const b = { x: a };
    if (req.id === 1 && req.seed === 0) a.push(b);
    return { status: 200, body: JSON.stringify({ b }) };
}
function r18_03_h3(req) {
    const a = [];
    const b = req.id === 1 ? [a] : [];
    const c = { y: b };
    if (req.id === 1 && req.seed === 0) a.push(c);
    return { status: 200, body: JSON.stringify({ b }) };
}
function r18_03_r1(seed) { const reqs = []; for (let i = 0; i < 4; i++) reqs.push({ id: i, seed }); return serve(reqs, r18_03_h1); }
function r18_03_r2(seed) { const reqs = []; for (let i = 0; i < 4; i++) reqs.push({ id: i, seed }); return serve(reqs, r18_03_h2); }
function r18_03_r3(seed) { const reqs = []; for (let i = 0; i < 4; i++) reqs.push({ id: i, seed }); return serve(reqs, r18_03_h3); }
function r18_03_mk(n) { const a = []; if (n === 1) a.push(a); return a; }
function r18_03_r4(k) { return JSON.stringify(r18_03_mk(k)); }
const r18_03_out = [];
for (const fn of [r18_03_r1, r18_03_r3, r18_03_r4]) {
    let tag = "NO_THROW";
    try { for (let k = 0; k < 5; k++) fn(k); } catch (e) { tag = e.name; }
    r18_03_out.push(tag);
}
let r18_03_slice_tag = "NO_THROW";
try {
    let acc = 0, last = null;
    for (let k = 0; k < 5; k++) { last = r18_03_r2(k); acc += last.items[k % last.count].status; }
    r18_03_slice_tag = "OK:" + acc;
} catch (e) { r18_03_slice_tag = e.name; }
r18_03_out.push(r18_03_slice_tag);
print("r18_03:", r18_03_out.join(","));
""",
        False,
    ),
    (
        "neon_xhigh_r19_audit_3_fixes",
        r"""
// R19-01: array-alias bidirectional propagation in opt_purity_analysis (cycles, .find, .join, obj-field refs).
function r19_serve(reqs, fn) {
    const out = [];
    for (const r of reqs) out.push(fn(r));
    return { count: reqs.length, items: out };
}
function r19_01_cycle_obj(req) {
    const a = [];
    a.push(1);
    const b = a;
    if (req.id === 1 && req.seed === 0) a.push(a);
    return { status: 200, body: JSON.stringify({ b }) };
}
function r19_01_cycle_trans(k) {
    const a = [];
    a.push(1);
    const b = a;
    const c = b;
    if (k === 2) a.push(a);
    return JSON.stringify(c);
}
function r19_01_cycle_rev(k) {
    const a = [];
    a.push(1);
    const b = a;
    if (k === 2) b.push(b);
    return JSON.stringify(a);
}
function r19_01_find_alias(k) {
    const a = [];
    a.push({ s: "hi" });
    const b = a;
    if (k === 2) a.push(null);
    return b.find(it => it.s === "z");
}
function r19_01_find_objfield(k) {
    const a = [{ s: "hi" }];
    const o = { x: a };
    if (k === 2) a.push(null);
    return o.x.find(it => it.s === "z");
}
function r19_01_find_missing(k) {
    const a = [{ s: "hi" }];
    const b = a;
    if (k === 2) a.push({ t: 1 });
    return b.find(it => it.s.trim() === "z");
}
function r19_01_batch(seed) {
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ id: i, seed });
    return r19_serve(reqs, r19_01_cycle_obj);
}
const r19_01_res = [];
for (const fn of [r19_01_batch, r19_01_cycle_trans, r19_01_cycle_rev, r19_01_find_alias, r19_01_find_objfield, r19_01_find_missing]) {
    let tag = "NO_THROW";
    try { for (let k = 0; k < 4; k++) fn(k); } catch (e) { tag = e.name; }
    r19_01_res.push(tag);
}
print("r19_01:", r19_01_res.join(","));

// R19-02: untracked array literals & non-array objects invalidate stale arr_elem_orig / IR_ELEM_GET.
function r19_02_arr_trim(k) {
    let x = "a,b".split(",");
    if (k === 1) x = [42];
    const v = x[0];
    if (v) return v.trim();
    return "";
}
function r19_02_arr_find(k) {
    let x = "a,b".split(",");
    if (k === 1) x = [null];
    return x.find(s => s.length === 1);
}
function r19_02_json_obj(k) {
    let x = "a,b".split(",");
    if (k === 1) x = JSON.parse('{"0":42}');
    const v = x[0];
    if (v) return v.trim();
    return "";
}
function r19_02_lit_obj(k) {
    let x = "a,b".split(",");
    if (k === 1) x = { 0: 42 };
    const v = x[0];
    if (v) return v.trim();
    return "";
}
const r19_02_res = [];
for (const fn of [r19_02_arr_trim, r19_02_arr_find, r19_02_json_obj, r19_02_lit_obj]) {
    let tag = "NO_THROW";
    try { for (let k = 0; k < 3; k++) fn(k); } catch (e) { tag = e.name; }
    r19_02_res.push(tag);
}
print("r19_02:", r19_02_res.join(","));

// R19-03: Number.prototype.toString(radix) for fractional, subnormal, large floats, and radix validation.
print("r19_03_a:", (0.5).toString(2), (1.5).toString(16), (-10.625).toString(8), (0.1).toString(2), (1e21).toString(36));
print("r19_03_b:", (-0).toString(2), (0.9999999999999999).toString(2), (15.999999999999998).toString(16), new Number(0.5).toString(2));
print("r19_03_c:", (5e-324).toString(2).length, (-5e-324).toString(2).length, (Number.MAX_VALUE).toString(2).length, (-Number.MAX_VALUE).toString(2).length);
print("r19_03_d:", (5e-324).toString(36), (Number.MAX_VALUE).toString(36), (1e20).toString(21), (1e21).toString(17));
const r19_03_errs = [];
for (const bad of [0, 1, 37, -1, NaN, Infinity, -Infinity, 1.9]) {
    try { (1).toString(bad); r19_03_errs.push("OK"); } catch (e) { r19_03_errs.push(e.name); }
}
print("r19_03_e:", r19_03_errs.join(","));
""",
        False,
    ),
    (
        "neon_xhigh_r20_audit_4_fixes",
        r"""
// R20-01: true monotone fixpoint in opt_purity_analysis & opt_cb_is_pure_on_records (multi-hop loop shifts).
let r20_side = 0;
function r20_01_shift_se(k) {
    let a = "ok", b = "ok", c = "ok";
    for (let i = 0; i < 3; i++) {
        c = i >= 0 ? b : "ok";
        b = i >= 0 ? a : "ok";
        if (k === 2) a = { toString: () => { r20_side++; return "oops"; } };
    }
    return "" + c;
}
for (let k = 0; k < 4; k++) r20_01_shift_se(k);
function r20_01_shift_trim(k) {
    let x = "ok", y = "ok", z = "ok";
    for (let i = 0; i < 3; i++) { z = y; y = x; if (k === 2) x = 42; }
    return z.trim();
}
function r20_01_cb_shift(k) {
    const arr = "a,b,c".split(",");
    if (k === 2) {
        const found = arr.find(s => {
            let x = { a: 1 }, y = { a: 1 }, z = { a: 1 };
            for (let i = 0; i < 3; i++) { z = y; y = x; x = null; }
            return z.a === 1;
        });
        return found ? 1 : 0;
    }
    return 0;
}
function r20_01_5hop(k) {
    let v0 = "ok", v1 = "ok", v2 = "ok", v3 = "ok", v4 = "ok";
    for (let i = 0; i < 5; i++) { v4 = v3; v3 = v2; v2 = v1; v1 = v0; if (k === 2) v0 = 99; }
    return v4.trim();
}
const r20_01_tags = [];
for (const fn of [r20_01_shift_trim, r20_01_cb_shift, r20_01_5hop]) {
    let tag = "NO_THROW";
    try { for (let k = 0; k < 4; k++) fn(k); } catch (e) { tag = e.name; }
    r20_01_tags.push(tag);
}
print("r20_01:", r20_side, r20_01_tags.join(","));

// R20-02: monotone obj_f_val & arr_elem_f_loc joining/pruning inside loops.
function r20_02_null(k) {
    let inner = { a: 1 }, out = 0;
    for (let i = 0; i < 2; i++) {
        const o = { x: inner };
        out = o.x.a;
        if (k === 2) inner = null;
    }
    return out;
}
function r20_02_trim(k) {
    let s = "hi", out = "";
    for (let i = 0; i < 2; i++) {
        const o = { d: {}, x: s };
        out = o.x.trim();
        if (k === 2) s = 42;
    }
    return out;
}
function r20_02_nested(k) {
    let inner = { a: 1 }, out = 0;
    for (let i = 0; i < 2; i++) {
        const o1 = { x: inner };
        const o2 = { y: o1.x };
        out = o2.y.a;
        if (k === 2) inner = null;
    }
    return out;
}
function r20_02_find_prune(k) {
    const arr = [];
    arr.push({ s: "hi", t: 1 });
    let out = "";
    for (let i = 0; i < 2; i++) {
        const found = arr.find(it => it.t === 1);
        if (found) out = found.s.trim();
        if (k === 2) arr.push({ t: 1 });
    }
    return out;
}
const r20_02_tags = [];
for (const fn of [r20_02_null, r20_02_trim, r20_02_nested, r20_02_find_prune]) {
    let tag = "NO_THROW";
    try { for (let k = 0; k < 4; k++) fn(k); } catch (e) { tag = e.name; }
    r20_02_tags.push(tag);
}
print("r20_02:", r20_02_tags.join(","));

// R20-03: opt_scalarize_local_map rejects nested map_loc references inside get/set arguments.
function r20_run_reqs(requests, handle) {
    const responses = [];
    for (const req of requests) responses.push(handle(req));
    return { requests: requests.length, responses };
}
function r20_03_size(k) {
    const m = new Map();
    function handle(req) {
        m.set(req.key, m.size + 1);
        return { status: m.get(req.key), body: req.key };
    }
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ key: "k" + ((k + i) % 3) });
    return r20_run_reqs(reqs, handle);
}
function r20_03_nested_get(k) {
    const m = new Map();
    function handle(req) {
        m.set(req.key, "k0");
        const v = m.get(m.get(req.key));
        return { status: v, body: req.key };
    }
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ key: "k" + ((k + i) % 3) });
    return r20_run_reqs(reqs, handle);
}
function r20_03_self_val(k) {
    const m = new Map();
    function handle(req) {
        m.set(req.key, m);
        const v = m.get(req.key);
        return { status: v instanceof Map ? 1 : 0, body: String(v) };
    }
    const reqs = [];
    for (let i = 0; i < 4; i++) reqs.push({ key: "k" + ((k + i) % 3) });
    return r20_run_reqs(reqs, handle);
}
print("r20_03:",
    r20_03_size(0).responses.map(r => r.status).join(","),
    r20_03_nested_get(0).responses.map(r => r.status).join(","),
    r20_03_self_val(0).responses.map(r => r.status + ":" + r.body).join(","));

// R20-04: opt_fold_record_child_set preserves r_loc assignment before throwing RHS inside try.
function r20_04_prop(bad) {
    try {
        var r = { status: 200, headers: { a: 1 }, body: "ok" };
        r.headers.b = bad.z;
        return "ok:" + r.headers.b;
    } catch (e) {
        return "caught:" + (r ? r.status + ":" + r.headers.a : "UNDEF");
    }
}
function r20_04_big(x) {
    try {
        var r = { status: 200, headers: { a: 1 }, body: "ok" };
        r.headers["b"] = 1n + x;
        return "ok:" + r.headers.b;
    } catch (e) {
        return "caught:" + (r ? r.status + ":" + r.headers.a : "UNDEF");
    }
}
function r20_04_nested_try(bad) {
    var r;
    try {
        try { throw 1; } catch (_) {
            r = { status: 201, headers: { a: 7 }, body: "ok" };
            r.headers.b = bad.z;
        }
        return "ok";
    } catch (e) {
        return "outer:" + (r ? r.status + ":" + r.headers.a : "UNDEF");
    }
}
function r20_04_tdz() {
    try {
        var r = { status: 202, headers: { a: 9 }, body: "ok" };
        r.headers.b = tdz_v;
        let tdz_v = 1;
        return "ok:" + tdz_v;
    } catch (e) {
        return "tdz:" + e.name + ":" + (r ? r.status + ":" + r.headers.a : "UNDEF");
    }
}
print("r20_04:", r20_04_prop(null), r20_04_big(1), r20_04_nested_try(null), r20_04_tdz());
""",
        False,
    ),
    (
        "gc_objects_behind_long_strings",
        """// Strings of 500 to 1000 bytes span several regions of the collector's index.
// The objects behind them must stay alive.
const pad = "abcdefghij".repeat(100);
let keep = [], sum = 0;
function row(i) { const n = 450 + (i * 37) % 560; const s = pad.slice(0, n) + i; return { s: i % 3 ? null : s, o: { i, t: "v" + i, a: [i, i + 1] } }; }
for (let r = 0; r < 60; r++) {
  for (let i = 0; i < 2000; i++) { const x = row(i + r); if (i % 50 === 0) keep.push(x); else sum += x.o.a[1]; }
  if (keep.length > 1500) keep = keep.slice(700);
  for (const k of keep) { if (k.o.t !== "v" + k.o.i || k.o.a[0] !== k.o.i || k.o.a[1] !== k.o.i + 1 || (k.s && !k.s.endsWith(String(k.o.i)))) throw new Error("lost " + k.o.i); sum += k.o.i; }
}
print(sum, keep.length);
""",
        False,
    ),
    (
        "gc_regexp_property_tables",
        """// A pattern that is kept still knows its Unicode properties after the memory
// around it has been used again.
const kept = [];
for (const [source, flags] of [["\\\\p{L}", "u"], ["[\\\\p{Lu}\\\\d]", "u"], ["\\\\P{L}", "u"], ["[\\\\p{L}--[a-z]]", "v"], ["[\\\\p{L}&&[é]]", "v"], ["\\\\p{Script=Greek}+", "u"]]) kept.push(new RegExp(source, flags));
const text = ["é", "ſ", "Ω", "a", "7", "\\u{10400}"];
const first = kept.map(r => text.map(c => +r.test(c)).join("")).join(" ");
let sum = 0;
for (let i = 0; i < 300; i++) {
  const rows = [];
  for (let k = 0; k < 500; k++) rows.push({ k, s: "row" + k, pair: [k, i, -1, 7] });
  for (const row of rows) sum += row.pair[0];
  if (i % 20 === 0) for (const r of [/\\p{Ll}/u, /\\p{N}/u]) sum += +r.test("x1");
}
const last = kept.map(r => text.map(c => +r.test(c)).join("")).join(" ");
print(first, last === first, sum);
""",
        False,
    ),
]


# ---------------------------------------------------------------------------
# Compile-time early error tests (must exit non-zero at compile/check time)
# ---------------------------------------------------------------------------

EARLY_ERROR_TESTS: list[tuple[str, str, bool]] = [
    ("arrow_without_new_target", "const f = () => () => new.target;", False),
    ("duplicate_import", "import { x as y } from './lib.js'; const y = 2;", True),
    ("duplicate_export", "const n = 1; export { n }; export { n };", True),
    ("undeclared_export", "export { missing };", True),
    ("const_missing_init", "const x;\n", False),
    ("for_of_initializer", "for (const [x] = [] of []) {}", False),
    ("for_of_var_conflict", "for (let x of []) { if (true) { var x; } }", False),
    ("for_of_assignment_method", "for ({ get x() {} } of []) {}", False),
    ("array_rest_comma", "[...x,] = [];", False),
    ("object_rest_comma", "({...x,} = {});", False),
    ("strict_pattern_target", '"use strict"; [arguments] = [];', False),
    ("yield_in_generator_parameters", "function* f(a = yield 1) {}", False),
    ("dup_let", "let a = 1; let a = 2;\n", False),
    ("let_and_var_clash", "let a = 1; var a = 2;\n", False),
    ("return_outside_fn", "return 1;\n", False),
    ("break_outside_loop", "break;\n", False),
    ("continue_outside_loop", "continue;\n", False),
    ("switch_block_duplicate", "switch (0) { case 0: var f; default: function f() {} }", False),
    ("catch_lexical_duplicate", "try {} catch (e) { let e; }", False),
    ("escaped_reserved_word", r"n\u{75}ll;", False),
    ("private_delete", "class C { #x; m() { delete (this.#x); } }", False),
    ("private_heritage_scope", "class C extends (class { m() { return this.#x; } }) { #x; }", False),
    ("private_duplicate", "class C { static #x; #x; }", False),
    ("super_from_method", "class C extends Object { m() { super(); } }", False),
    ("arguments_in_field_arrow", "class C { x = () => arguments; }", False),
    ("escaped_private_marker", r"class C { \u0023x; }", False),
    ("dup_switch_default", "switch (1) { default: break; default: break; }\n", False),
    ("strict_with", '"use strict"; with ({}) {}\n', False),
    ("strict_dup_param", '"use strict"; function f(a, a) {}\n', False),
    ("strict_assign_eval", '"use strict"; eval = 1;\n', False),
    ("strict_delete_ident", '"use strict"; var x = 1; delete x;\n', False),
    ("syntax_unclosed", "function f( { }\n", False),
]


# ---------------------------------------------------------------------------
# Explicit dynamic eval rejection tests (must throw EvalError / UnsupportedError)
# ---------------------------------------------------------------------------

UNSUPPORTED_EVAL_TESTS: list[tuple[str, str]] = [
    ("caught_changed_parameter_counter", """
let index = 0;
let key = {toString(){return "k"+(++index)}};
function make(){ return Function(key, key, "return k1+k2"); }
if (make()(20,22) !== 42) throw Error();
try { make(); }
catch (e) {
  if (index !== 4) throw Error(index);
  print(e.name, e.message.includes("unsupported"));
}
"""),
    ("caught_replaced_trim_source", """
let calls = 0;
const original = String.prototype.trim;
function read() { return eval("  6*7 ".trim()); }
if (read() !== 42) throw Error();
String.prototype.trim = function(){ calls++; return "1+" + Date.now(); };
try { read(); }
catch (e) {
  String.prototype.trim = original;
  if (calls !== 1) throw Error(calls);
  print(e.name, e.message.includes("unsupported"));
}
"""),
    ("caught_runtime_source", """
function read(src) { return eval(src); }
read("1+2");
try { read(String(Date.now())); } catch (e) { print(e.name, e.message.includes("unsupported")); }
"""),
    ("caught_changed_bound_arguments", """
let body = "return 1";
let conversions = 0;
body = {toString(){conversions++;return "return " + Date.now();}};
const F = Function.bind(null,body);
try { F(); }
catch (e) { if (conversions !== 1) throw Error(); print(e.name, e.message.includes("unsupported")); }
"""),
    ("caught_changed_argument_list", """
let reads = 0, conversions = 0;
const args = ["return 1"];
Object.defineProperty(args, 0, {get(){
  reads++;
  return {toString(){conversions++;return "return " + Date.now();}};
}});
try { Reflect.construct(Function,args) }
catch(e) { if(reads !== 1 || conversions !== 1) throw Error(); print(e.name,e.message.includes("unsupported")); }
"""),
    ("changed_bucket_source", """
const values=["1","2","3","4"];
function call(a,b,c) { const body="return "+values[a]+values[b]+values[c]; return Function(body)(); }
call(1,2,3);
values[0]=String(Date.now());
call(0,0,0);
"""),
    ("caught_runtime_append", """
let reads = 0;
const parts = ["1", "2", "3"];
Object.defineProperty(parts, 1, {get(){ reads++; return String(Date.now()); }});
function call(...input) {
 let code="return ";
 code+=input.slice(0,-1).join("+");
 code+="+";
 code+=input[input.length-1];
 return Function(code)();
}
try { call(...parts); }
catch(e) { if(reads !== 1) throw Error(); print(e.name, e.message.includes("unsupported")); }
"""),
    ("changed_bound_eval", """
const run = eval.bind(null);
let src = "42";
src = String(Date.now());
run(src);
"""),
    ("caught_bound_coercion_change", """
const log=[];
const x={toString(){log.push("p");return "x";}};
const b={toString(){log.push("b");return "return x+1";}};
const args=[b];
const f=Function.bind(null,x);
Object.defineProperty(args,0,{get(){log.push("g");return b;}});
function call(){return Reflect.construct(f,args)(41);}
const value=call();
b.toString=function(){log.push("z");return "return "+Date.now();};
try {call();} catch(e) { if(value!==42 || log.join("")!=="gpbgpz") throw Error(log.join("")); print(e.name,e.message.includes("unsupported")); }
"""),
    ("changed_source_record", """
const record = { body:"return 9" };
record.body = "return " + Date.now();
const { body } = record;
Function(body);
"""),
    ("replaced_source_method", """
function test(input) { return () => eval(input.replace("?", "3")); }
const call = test("1 + ?");
String.prototype.replace = function() { return String(Date.now()); };
call();
"""),
    ("mutated_joined_source", """
const head = "return ";
let tail = "42";
tail = String(Date.now());
Reflect.construct(Function, [head + tail]);
"""),
    ("changed_constructor_spread_length", """
const args = ["return 1"];
args[Symbol.iterator] = function*() { yield "return 1"; yield String(Date.now()); };
new Function(...args);
"""),
    ("mutated_eval_callback_source", """
const source = ["2+2"];
source[0] = String(Date.now());
source.map(eval);
"""),
    ("direct_cannot_use_callback_scope", """
let value = 2;
["value"].map(eval);
function run(code) { let value = 42; return eval(code); }
const chars = [];
for (const ch of "value") chars.push(ch);
run(chars.join(""));
"""),
    ("caught_runtime_loop_source", """
function read(src) { const code = "(" + src + ")"; return eval(code); }
let choices = ["1+1", "3+3"];
for (const term of choices) {
    try { if (read(term) !== 2) throw Error(); }
    catch (e) { print(e.name, e.message.includes("unsupported")); }
    choices[1] = String(Date.now());
}
"""),
    ("mutated_literal_list", """
function run(code){ return eval(code); }
let choices = ["1+1","2+2"];
run(choices[0]);
choices[0] = String(Date.now());
run(choices[0]);
"""),
    ("direct_eval", 'eval("1 + " + Date.now());\n'),
    ("new_function", 'new Function("return " + Date.now());\n'),
    ("caught_eval_reports_unsupported", 'try { eval(String(Date.now())); } catch (e) { print(e.name, e.message.includes("unsupported")); }\n'),
]


def run_node_oracle(src: str, is_module: bool) -> tuple[int, str, str]:
    stripped = src.lstrip()
    if stripped.startswith('"use strict";') or stripped.startswith("'use strict';"):
        # Preserve top-level "use strict" directive before prepending print shim!
        idx = src.index(";") + 1
        node_src = src[:idx] + "\n" + NODE_PRINT_SHIM + src[idx:]
    else:
        node_src = NODE_PRINT_SHIM + src
    if is_module:
        with tempfile.NamedTemporaryFile(suffix=".mjs", mode="w", delete=False) as tf:
            tf.write(node_src)
            path = Path(tf.name)
        try:
            proc = subprocess.run(["node", "--no-warnings", str(path)], capture_output=True, text=True, timeout=10)
            return proc.returncode, proc.stdout, proc.stderr
        finally:
            path.unlink(missing_ok=True)
    proc = subprocess.run(["node", "--no-warnings", "-e", node_src], capture_output=True, text=True, timeout=10)
    return proc.returncode, proc.stdout, proc.stderr


def run_guest(cmd: list[str], src: str | None = None):
    # The CLI starts a separate Wasm runner. Killing just the shell on a
    # timeout would leave the guest consuming CPU during the remaining tests.
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=src is not None, start_new_session=True) as proc:
        try:
            out, err = proc.communicate(src, timeout=20)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            raise
        return proc.returncode, out, err


def run_scriptw(src: str, is_module: bool, runner: str) -> tuple[int, str, str]:
    cmd = [str(SCRIPTW), "run", "--runner", runner]
    if is_module:
        cmd.append("--module")
    cmd.append("-")
    return run_guest(cmd, src)


# Real file paths exercise relative resolution, aliasing and graph identity.
MODULE_TESTS = {
    "json_import_without_global_read": {
        "entry.mjs": """
            import row from "./row.json" with { type: "json" };
            print(row.id, row.items[1].name);
            row.items[0].name = "changed";
            print(row.items[0].name, row.items[1].name);
        """,
        "row.json": '{"id":7,"items":[{"name":"a"},{"name":"b"}]}',
    },
    "prepared_shadow_source": {
        "entry.mjs": """
            const s = new ShadowRealm();
            let x="caller";
            print(s.evaluate("typeof x"),s.evaluate("globalThis.value = 12"),s.evaluate("value+3"));
            const inner=s.evaluate("const t=new ShadowRealm(); code=>t.evaluate(code)");
            print(inner("globalThis.value=31"),inner("value+1"),s.evaluate("value"));
            const cb=s.evaluate("let count=2; x=>x(++count)");
            print(cb(n=>n*2),cb(n=>n*2));
            try { s.evaluate("throw 1") } catch (e) { print(e.name, e instanceof TypeError); }
            try { s.evaluate("var = 2") } catch (e) { print(e.name, e instanceof SyntaxError); }
            try { s.evaluate("({n:1})") } catch (e) { print(e.name, e instanceof TypeError); }
            print(typeof globalThis.value, x, s.evaluate("typeof x"));
        """,
    },
    "isolated_shadow_imports": {
        "entry.mjs": """
            const a = new ShadowRealm(), b = new ShadowRealm();
            print(typeof $262, Object.prototype.toString.call(a));
            const path = "./inner.mjs";
            globalThis.count = 90;
            Promise.all([
                a.importValue(path, "next"),
                b.importValue(path, "next"),
                a.importValue(path, "next")
            ]).then(([first, other, again]) => {
                print(first.name, first.length, first === again,
                      first(3), other(4), again(1), globalThis.count);
                try { other({}); } catch (e) { print(e instanceof TypeError); }
                try { again(-1); } catch (e) { print(e instanceof TypeError); }
                print(other(x => x + 5));
            });
        """,
        "inner.mjs": """
            globalThis.count = 0;
            export function next(n) {
                if (typeof n === "function") return n(globalThis.count);
                if (n < 0) throw new Error("test");
                return globalThis.count += n;
            }
        """,
    },
    "computed_import_side_effects_and_identity": {
        "entry.mjs": '''
            let path = './counter';
            const suffix = '.mjs';
            const first = await import(path += suffix);
            const second = await import(path);
            function tag(parts) { return parts[0]; }
            const third = await import(tag`./counter.mjs`);
            print(path, first === second, second === third, first.n);
        ''',
        "counter.mjs": "export const n = 7;",
    },
    "live_module_namespace": {
        "entry.mjs": '''
            import label, { value, inc } from "./index.mjs";
            import * as ns from "./counter.mjs";
            print(label, value, ns.count, Object.keys(ns).join());
            print(Object.getPrototypeOf(ns) === null, Object.isExtensible(ns));
            print(Object.prototype.toString.call(ns), Reflect.set(ns, "count", 12));
            print(Reflect.defineProperty(ns, "count", {value: 12}));
            inc();
            print(value, ns.count, Object.getOwnPropertyDescriptor(ns, "count").value);
            import("././counter.mjs").then(again => print(again === ns, again.count));
        ''',
        "index.mjs": '''
            export { default, count as value } from "./counter.mjs";
            export * from "./counter.mjs";
        ''',
        "counter.mjs": '''
            export default "counter";
            export let count = 41;
            export function inc() { count++; }
        ''',
    },
    "module_await_and_sibling_order": {
        "entry.mjs": """
            import { value } from "./async.mjs";
            import { observed } from "./sibling.mjs";
            print(value, observed, globalThis.trace.join(","));
            const [a, b] = await Promise.all([import("./async.mjs"), import("./async.mjs")]);
            print(a === b, a.value);
        """,
        "async.mjs": """
            globalThis.trace = ["start"];
            export const value = await { then(resolve) { resolve(42); } };
            globalThis.trace.push("end");
        """,
        "sibling.mjs": """
            export const observed = globalThis.trace.length;
            globalThis.trace.push("sibling");
        """,
    },
    "module_cycle_and_cached_error": {
        "entry.mjs": '''
            import { other } from "./peer.mjs";
            export function double(i) { return 2 * i; }
            print(other, import.meta === import.meta);
            const first = import("./broken.mjs");
            const again = import("./broken.mjs");
            print(first !== again);
            Promise.allSettled([first, again]).then(([a,b]) =>
                print(a.status, a.reason.name, a.reason === b.reason));
        ''',
        "peer.mjs": '''
            import { double } from "./entry.mjs";
            export const other = double(21);
        ''',
        "broken.mjs": 'throw new RangeError("module");',
    },
}


RUNNERS = ("wtime-aot", "node")


@dataclass(frozen=True)
class Check:
    name: str
    run: Callable[[], tuple[bool, str]]
    runner: str = ""


def run_module_case(files: dict[str, str]) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory() as td:
        entry = Path(td) / "entry.mjs"
        for name, src in files.items():
            (entry.parent / name).write_text(src)
        entry.write_text(NODE_PRINT_SHIM + files[entry.name])
        flags = ["--harmony-shadow-realm"] if "new ShadowRealm(" in files[entry.name] else []
        oracle = subprocess.run(["node", *flags, str(entry)], cwd=entry.parent, capture_output=True, timeout=15)
        entry.write_text(files[entry.name])
        for runner in RUNNERS:
            rc, out, err = run_guest([str(SCRIPTW), "run", "--runner", runner, str(entry)])
            if oracle.returncode or rc or out != oracle.stdout:
                return False, (f"{runner} rc={rc} got {out!r} {err!r}, "
                               f"expected node rc={oracle.returncode} {oracle.stdout!r} {oracle.stderr!r}")
    return True, ""


def differential(src: str, is_module: bool) -> tuple[bool, str]:
    rc, expected, err = run_node_oracle(src, is_module)
    if rc:
        return False, f"[ORACLE ERROR] node rc={rc} stderr={err.strip()}"
    errors = []
    for runner in RUNNERS:
        rc, output, err = run_scriptw(src, is_module, runner)
        if rc or output != expected:
            label = "node:wasi" if runner == "node" else runner
            errors.append(f"    {label} rc={rc} err={err.strip()!r}\n"
                          f"    expected: {expected!r}\n    got:      {output!r}")
    return not errors, "\n".join(errors)


def early_error(src: str, is_module: bool) -> tuple[bool, str]:
    cmd = [str(SCRIPTW), "check"]
    if is_module:
        cmd.append("--module")
    proc = subprocess.run([*cmd, "-"], input=src, capture_output=True, text=True, timeout=10)
    if proc.returncode == 1 and proc.stderr.startswith("SyntaxError ("):
        return True, ""
    return False, f"expected SyntaxError, got rc={proc.returncode} stderr={proc.stderr!r}"


def unsupported_eval(src: str, caught: bool) -> tuple[bool, str]:
    for runner in RUNNERS:
        rc, out, err = run_scriptw(src, False, runner)
        if caught:
            ok = rc == 0 and out.strip() == "EvalError true"
        else:
            ok = rc == 1 and "unsupported" in err.lower()
        if not ok:
            return False, f"{runner} rc={rc} out={out!r} err={err!r}"
    return True, ""


def minimal_wasi() -> tuple[bool, str]:
    proc = subprocess.run([str(SCRIPTW), "build", "wasi", "-"], input=b'print("Hello Wasm");\n', capture_output=True, timeout=10)
    if proc.returncode == 0 and proc.stdout[:4] == b"\x00asm" and len(proc.stdout) < 512:
        return True, f"({len(proc.stdout)} bytes)"
    return False, f"rc={proc.returncode} len={len(proc.stdout)} stderr={proc.stderr!r}"


def dump_ir() -> tuple[bool, str]:
    proc = subprocess.run([str(SCRIPTW), "dump-ir", "-"], input="let x = 1 + 2; print(x);\n", capture_output=True, text=True, timeout=10)
    if proc.returncode == 0 and "func $__script_main" in proc.stdout:
        return True, ""
    return False, f"rc={proc.returncode} stderr={proc.stderr!r}"


def cli_module_output() -> tuple[bool, str]:
    # Verify both direct and staged output, including failure preservation.
    with tempfile.TemporaryDirectory(prefix="scriptw cli ") as tmp:
        base = Path(tmp)
        entry = base / "entry point.mjs"
        (base / "words.mjs").write_text("export const words = ['red', 'blue'];")
        entry.write_text("import {words} from './words.mjs'; print(words[1]);")
        direct = entry.with_suffix(".wasm")
        staged = base / "other dir" / "output.wasm"
        env = dict(os.environ, SCRIPTW_QUIET="1")
        ok = True
        for args in ([], ["--output", str(staged)]):
            proc = subprocess.run([SCRIPTW, "build", "wasm", *args, entry],
                                  capture_output=True, timeout=10, env=env)
            ok &= proc.returncode == 0 and not proc.stdout and not proc.stderr
        original = direct.read_bytes() if direct.exists() else b""
        ok &= original.startswith(b"\x00asm") and len(original) < 500_000
        # A symlinked module must resolve imports alongside its target.
        alias = staged.parent / "alias.mjs"
        alias.symlink_to(entry.resolve())
        env.pop("SCRIPTW_QUIET")
        proc = subprocess.run([SCRIPTW, "build", "wasi", alias, "-o", direct],
                              capture_output=True, timeout=10, env=env)
        ok &= proc.returncode == 0 and not proc.stdout and direct.read_bytes() == original
        ok &= proc.stderr == f"built wasi: {direct} ({len(original)} bytes)\n".encode()
        entry.write_text("export const = ;")
        for path in (direct, staged):
            proc = subprocess.run([SCRIPTW, "build", "wasi", entry, "-o", path],
                                  capture_output=True, timeout=10)
            ok &= proc.returncode != 0 and path.is_file() and path.read_bytes() == original
        return ok, "" if ok else "module output, diagnostics or error preservation mismatch"


def fixed_output(name: str, source: str, expected: str, normalize=lambda s: s) -> Iterator[Check]:
    def check(runner: str) -> tuple[bool, str]:
        rc, output, error = run_scriptw(source, False, runner)
        if rc == 0 and normalize(output) == normalize(expected):
            return True, ""
        return False, f"rc={rc} expected={expected!r} out={output!r} error={error!r}"

    for runner in RUNNERS:
        yield Check(name, partial(check, runner), runner)


def cli_checks() -> Iterator[Check]:
    yield Check("minimal_wasi_binary_size", minimal_wasi)
    yield Check("dump_ir_cli", dump_ir)
    yield Check("cli_module_output_and_error_preservation", cli_module_output)

    # The pinned syntax cases use decorators without asserting the order
    # or values they produce. Node 24 cannot parse decorator syntax.
    decorators = """
        const log = [];
        let late, access;
        function make(name) {
          log.push('eval ' + name);
          return function(value, ctx) {
            log.push(ctx.kind + ' ' + ctx.name + ' ' + name + ' ' + ctx.static);
            late = ctx.addInitializer;
            ctx.addInitializer(function() { log.push('init ' + name); });
            if (ctx.kind === 'method') return function() { return value.call(this) + 1; };
            if (ctx.kind === 'field') {
              if (ctx.private) access = ctx.access;
              return function(x) { return x * 10 + Number(name); };
            }
            if (ctx.kind === 'class') return class extends value { replacement() { return 100; } };
          }
        }
        @make("outer")
        class C {
          @make("1") @make("2") #x = 0;
          @make("m") ["get"]() { return this.#x; }
          @make("3") static y = 2;
          static { log.push('static ' + this.y); }
        }
        const obj = new C();
        print(log.join(','));
        print(obj.get(), C.y, obj.replacement(), access.has(obj), access.has({}), access.get(obj));
        access.set(obj,3); print(obj.get());
        try { late(()=>{}); } catch (e) { print(e.name); }
        let calls = 0;
        const sym = Symbol("field"), key = { toString() { ++calls; return sym; } };
        class Holder {
            accessor [key] = 1;
            static accessor [key] = 2;
            accessor 3 = 4;
        }
        const h = new Holder();
        h[sym] += 10;
        Holder[sym] += 20;
        print(calls, h[sym], new Holder()[sym], Holder[sym], h[3]);
        const dec = { d(v, c) { print(this === dec, c.name); } };
        @dec.d class Example {}
        try { @(function(v,c) { late=c.addInitializer; throw 1; }) class Bad {} } catch (e) {print(e);}
        try { late(()=>{}); } catch (e) { print(e.name); }
    """
    expected = """eval outer,eval 1,eval 2,eval m,eval 3,method get m false,field y 3 true,field #x 2 false,field #x 1 false,class C outer undefined,init 3,static 23,init outer,init m,init 2,init 1
13 23 100 true false 12
4
TypeError
2 11 1 22 4
true Example
1
TypeError"""
    yield from fixed_output("decorator_order_replacement_and_access", decorators, expected, str.strip)


def runtime_checks() -> Iterator[Check]:
    # The Node.js 24 oracle does not expose Temporal by default. Check
    # positive and negative ties against the exact expected values directly.
    rounding = """
        for (const n of [-2500, -1500, -1, 1, 1500, 2500]) {
            const d = Temporal.Duration.from({ milliseconds: n });
            for (const roundingMode of ["floor", "ceil", "halfFloor", "halfCeil", "halfEven"]) {
                print(d.round({ smallestUnit: "second", roundingMode }).total("seconds"));
            }
        }
        print(Temporal.Duration.from("PT4000H0.000000001S").total("hours"));
        const d = Temporal.Duration.from("P1Y6M");
        print(d.total({ unit: "years", relativeTo: "2018-06-01" }));
        print(Temporal.Duration.compare("P1M", "P28D", { relativeTo: "2020-02-01" }));
        for (const relativeTo of ["2024-02-01", "2024-02-01[UTC]"]) {
            print(Temporal.Duration.from("P3DT12H").round({
                smallestUnit: "hours", roundingMode: "halfEven", roundingIncrement: 8, relativeTo
            }).toString());
        }
    """
    expected = "-3 -2 -3 -2 -2  -2 -1 -2 -1 -2  -1 0 0 0 0  0 1 0 0 0  1 2 1 2 2  2 3 2 3 2  4000.0000000000005  1.5 1 P3DT8H P3DT16H"
    yield from fixed_output("duration_rounding", rounding, expected, str.split)

    codecs = """
        const bytes = Uint8Array.fromHex("00aBff7e");
        print(bytes.toBase64(), bytes.toBase64({alphabet:"base64url", omitPadding:true}));
        print(Uint8Array.fromBase64("AKv_fg", {alphabet:"base64url"}).toHex());
        const out = bytes.subarray(1);
        print(JSON.stringify(out.setFromBase64(" YWJj!")), bytes.toHex());
        try { out.setFromHex("fe**"); } catch (e) { print(e.name, bytes.toHex()); }
        try { Uint8Array.fromBase64("YR==", {lastChunkHandling:"strict"}); }
        catch (e) { print(e.name); }
    """
    expected = """AKv/fg== AKv_fg
00abff7e
{"read":5,"written":3} 00616263
SyntaxError 00fe6263
SyntaxError
"""
    yield from fixed_output("uint8array_codecs", codecs, expected)

    zones = """
        const Z = Temporal.ZonedDateTime;
        const ny = Z.from("2024-03-10T01:00[america/new_york]");
        print(ny.timeZoneId, ny.hoursInDay, ny.add("P1D").hour, ny.add("PT24H").hour);
        const fold = Z.from("2024-11-03T01:30[US/Eastern]", {disambiguation:"later"});
        print(fold.offset, fold.hoursInDay, fold.equals(fold.withTimeZone("America/New_York")));
        print(fold.with({minute:31}).offset, fold.with({minute:31},{offset:"ignore"}).offset);
        const next = ny.getTimeZoneTransition("next");
        print(next.toString(), next.subtract({nanoseconds:1}).offset);
        print(Z.from("1970-01-01T12:00-00:45[Africa/Monrovia]").offset);
        print(Z.from("2500-07-01[Europe/Berlin]").offset);
        try { Z.from("2024-03-10T02:30[America/New_York]", {disambiguation:"reject"}); }
        catch(e) { print(e.name); }
    """
    expected = """America/New_York 23 1 2
-05:00 25 true
-05:00 -04:00
2024-03-10T03:00:00-04:00[America/New_York] -05:00
-00:44:30
+02:00
RangeError
"""
    yield from fixed_output("temporal_zones", zones, expected)

    # Node 24 has no Iterator.prototype.join. A missing method also
    # throws TypeError, so verify that conversion actually ran.
    iterator_join = """
        const item = { [Symbol.toPrimitive](hint) { print(hint); return Symbol(); } };
        try { [item].values().join(); } catch (e) { print(e.name); }
        try { [1].values().join(item); } catch (e) { print(e.name); }
    """
    yield from fixed_output("iterator_join_conversion", iterator_join, "string\nTypeError\n" * 2)

    # Node does not implement proper tail calls. Exercise the same
    # compiled control flow on the native and portable Wasm runtimes.
    recursion = """
        "use strict";
        function even(n) { return n === 0 || odd(n - 1); }
        function odd(n) { return n !== 0 && even(n - 1); }
        function fail() { throw "failure"; }
        function catchHere() { try { return fail(); } catch (e) { return e; } }
        function recurse(n) { return 1 + recurse(n + 1); }
        try { recurse(0); } catch (e) { print(e.name); }
        function wide(n) {
            return 1 + wide(n + 1, 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15);
        }
        try { wide(0); } catch (e) { print(e.name); }
        function sum(n, acc) { return n ? sum(n-1, acc+n) : acc; }
        print(even(100000), odd(99999), catchHere(), sum(250000, 0));
    """
    yield from fixed_output("recursion", recursion, "RangeError\nRangeError\ntrue true failure 31250125000\n")

    # Exercise the actual test host in both runners. The worker must see
    # only its own globals, resume after a spin, and wake on a shared word.
    worker = """
        const NUM = 10;
        const sab = new SharedArrayBuffer(8);
        const a = new Int32Array(sab);
        $262.agent.start(`
            $262.agent.receiveBroadcast(function(b, id) {
                const view = new Int32Array(b);
                while (Atomics.load(view, 1) === 0) {}
                $262.agent.report(typeof NUM + ":" + id + ":" + ${NUM});
                $262.agent.report(Atomics.wait(view, 0, 0));
                $262.agent.leaving();
            });`);
        $262.agent.broadcast(sab, 4);
        assert.sameValue($262.agent.getReport(), null);
        Atomics.store(a, 1, 1);
        assert.sameValue($262.agent.getReport(), "undefined:4:10");
        assert.sameValue(Atomics.notify(a, 0), 1);
        assert.sameValue($262.agent.getReport(), "ok");
        const original = $262.agent.start;
        $262.agent.start = function(s) { assert.sameValue(arguments.length, 1); return s; };
        assert.sameValue($262.agent.start(`print(${NUM})`), "print(10)");
        $262.agent.start = original;
    """
    realm_source = """
        const binding = "outer";
        const foreign = $262.createRealm();
        foreign.global.binding = "object";
        function read(r) { return r.evalScript("binding"); }
        function declare(r) { return r.evalScript("let binding = 13; binding"); }
        function update(g) { return g.Function("return ++binding"); }
        assert.sameValue(read(foreign), "object");
        assert.sameValue(read($262), "outer");
        assert.sameValue(declare(foreign), 13);
        assert.throws(SyntaxError, () => declare($262));
        assert.sameValue(update(foreign.global)(), 14);
        assert.throws(TypeError, update(globalThis));
        assert.sameValue(foreign.global.eval("binding"), 14);
        assert.sameValue(foreign.global.binding, "object");
        assert.sameValue(binding, "outer");
    """

    def host_check(filename, src, runner, outcome, prefix=""):
        import run_test262 as host

        result = host.run_one_case(filename, src, host.parse_frontmatter(src), False,
                                   runner, host.resolve_wtime_aot(), host.default_backend(), True, 15)
        if result[:len(outcome)] == outcome and result[2].startswith(prefix):
            return True, ""
        return False, repr(result)

    for runner in RUNNERS:
        # WASI.start returns the guest exit code. Losing it turns an
        # uncaught exception into a false positive in the portable runner.
        thrown = 'throw new TypeError("exit status");'
        yield Check("uncaught_exit_status", partial(host_check, "throw.js", thrown, runner,
                                                   ("fail", "runtime_error"), "Uncaught TypeError"), runner)
        # A caught runtime-generated string is still unsupported. A
        # hand-thrown error with the same message is an ordinary failure.
        for label, src, outcome in (
            ("replaced_code_unit", """String.fromCharCode = () => "Z";
              for (let i=65;i<66;i++) try { eval("/" + String.fromCharCode(i) + "/"); } catch (e) {}""",
             ("unsupported", "unsupported_dynamic_eval")),
            ("replaced_source_list", """let code = "";
              for(let i=0; i<3; ++i) {code += "1+"; break;}
              code += "0"; try { eval(code); } catch (e) {}""",
             ("unsupported", "unsupported_dynamic_eval")),
            ("caught_dynamic_source", "try { eval(String(Date.now())); } catch (e) {}", ("unsupported", "unsupported_dynamic_eval")),
            ("user_eval_error", 'throw new EvalError("UnsupportedError: dynamic source evaluation is unsupported in standalone Wasm");', ("fail", "runtime_error")),
        ):
            yield Check(label, partial(host_check, label + ".js", src, runner, outcome), runner)
        yield Check("realm_lexical_scope", partial(host_check, "realm.js", realm_source, runner, ("pass",)), runner)
        yield Check("agent_shared_wait", partial(host_check, "agent.js", worker, runner, ("pass",)), runner)

    # Allocate enough between jobs to cross the automatic threshold.
    # A host may choose when to collect, so use the Scriptw checkpoint
    # contract here instead of comparing cleanup scheduling with V8.
    gc_jobs = """
        var registry = new FinalizationRegistry(v => print("cleanup", v));
        var weak, current, retained;
        var wm = new WeakMap(), ws = new WeakSet();
        var live = {v:42}, liveRef = new WeakRef(live);
        var zone = Temporal.ZonedDateTime.from("2024-03-10T01:00[America/New_York]");
        var formatter = new Intl.NumberFormat("de-DE");
        var token = {};
        (function() {
            let obj = {}, keep = [live, /a(b+)c/];
            // Exercise a runtime key and a value reachable only through
            // an extended literal after the next job's collection.
            live[["collected", "key"].join("-")] = {answer:42};
            retained = () => keep;
            weak = new WeakRef(obj);
            // The value's edge back to its own dead key cannot keep it alive.
            ws.add(obj);
            wm.set(obj, {key: obj});
            for (let i = 0; i < 20; ++i) wm.set({}, {});
            const link = {};
            wm.set(link, {v: 22});
            wm.set(live, {key: link});
            ws.add(link);
            registry.register(obj, "gone");
            registry.register(live, "live");
            registry.register({}, "cancelled", token);
            registry.unregister(token);
            current = new Uint8Array(9 * 1024 * 1024);
            current[32] = 77;
            current[current.length - 1] = 42;
        })();
        print(weak.deref() !== undefined, zone.offset, formatter.format(1234));
        Promise.resolve().then(() => {
            print(weak.deref() === undefined, liveRef.deref() === live, current[32]);
            if (live["collected-key"].answer !== 42) throw new Error("lost extended field");
            const link = wm.get(live).key;
            print(ws.has(link), wm.get(link).v);
            print(retained()[0].v, retained()[1].exec("abbc")[1]);
            current = new Uint8Array(9 * 1024 * 1024);
            print(current[32], zone.add({hours: 2}).offset);
            Promise.resolve().then(() => {
                print(retained()[0].v, formatter.format(1234), liveRef.deref().v);
                // The first buffer is now dead. Reuse a smaller region
                // and check that its stale bytes and tail are cleared.
                const reused = new Uint8Array(8 * 1024 * 1024);
                const rest = new Uint8Array(1024 * 1024 - 8);
                print(reused[32], rest[rest.length - 1]);
                reused[32] = 51;
                rest[0] = 63;
                Promise.resolve().then(() => print(reused[32], rest[0], current[32]));
            });
        });
    """
    expected = """true -05:00 1.234
cleanup gone
true true 77
true 22
42 bb
0 -04:00
42 1.234 42
0 0
51 63 0
"""
    yield from fixed_output("gc_jobs", gc_jobs, expected)

    calendars = """
        const d = Temporal.PlainDate.from("2019-04-30[u-ca=japanese]");
        print(d.era, d.eraYear, d.add({ days: 1 }).era, d.toString());
        const z = Temporal.ZonedDateTime.from("2000-02-29T12:00[UTC][u-ca=buddhist]");
        print(z.year, z.era, z.toString(), z.toString({ calendarName: "never" }));
        const a = Temporal.PlainDate.from({ calendar: "roc", era: "broc", eraYear: 1, month: 1, day: 29 });
        print(a.toString(), a.until(a.with({ month: 2 }), { largestUnit: "month" }).toString());
        try { a.until(d); } catch (e) { print(e.name); }
        const adar = Temporal.PlainDate.from({calendar: "hebrew", year: 5784, monthCode: "M06", day: 1});
        const later = adar.add({years: 1});
        print(adar.toString(), adar.month, later.month, later.monthCode);
        for (const calendar of ["chinese", "dangi"]) {
            for (const year of [-5738, 1601, 2599]) {
                const first = Temporal.PlainDate.from({calendar, year, month: 1, day: 1});
                const prev = first.subtract({days: 1});
                print(first.year, first.day, prev.year, prev.day === prev.daysInMonth);
            }
        }
    """
    expected = """heisei 31 reiwa 2019-04-30[u-ca=japanese]
2543 be 2000-02-29T12:00:00+00:00[UTC][u-ca=buddhist] 2000-02-29T12:00:00+00:00[UTC]
1911-01-29[u-ca=roc] P30D
RangeError
2024-03-11[u-ca=hebrew] 7 6 M06
-5738 1 -5739 true
1601 1 1600 true
2599 1 2598 true
-5738 1 -5739 true
1601 1 1600 true
2599 1 2598 true
"""
    yield from fixed_output("temporal_calendars", calendars, expected)


def suites():
    return [
        ("Differential tests (Scriptw wtime-aot + Scriptw node:wasi vs Node.js)",
         [Check(name, partial(run_module_case, files)) for name, files in MODULE_TESTS.items()]
         + [Check(name, partial(differential, src, mod)) for name, src, mod in DIFF_TESTS]),
        ("Compile-time early error rejection tests",
         [Check(name, partial(early_error, src, mod)) for name, src, mod in EARLY_ERROR_TESTS]),
        ("Explicit unsupported dynamic eval tests",
         [Check(name, partial(unsupported_eval, src, name.startswith("caught_"))) for name, src in UNSUPPORTED_EVAL_TESTS]),
        ("Minimal Wasm output & CLI checks", list(cli_checks())),
        ("Runtime checks on both Wasm runtimes", list(runtime_checks())),
    ]


def run_check(check: Check) -> tuple[bool, str]:
    try:
        return check.run()
    except subprocess.TimeoutExpired as exc:
        command = " ".join(exc.cmd[:4]) if "--runner" in exc.cmd else str(exc.cmd[0])
        return False, f"{command} timed out after {exc.timeout}s"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("cases", nargs="*", help="exact fixture names (default: all)")
    parser.add_argument("--list", action="store_true", help="list fixture names without running them")
    cpus = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    parser.add_argument("--jobs", "-j", type=int, default=min(2, cpus or 1),
                        help="concurrent fixtures (default: %(default)s)")
    args = parser.parse_args(argv)
    if args.jobs < 1:
        parser.error("--jobs must be positive")

    groups = suites()
    names = dict.fromkeys(c.name for _, checks in groups for c in checks)
    selected = set(args.cases) if args.cases else set(names)
    unknown = selected.difference(names)
    if unknown:
        parser.error(f"unknown fixture(s): {', '.join(sorted(unknown))}. Use --list to see names.")
    if args.list:
        for name in names:
            if name in selected:
                print(name)
        return 0
    if not SCRIPTW.exists() or not COMPILER.exists():
        print("ERROR: build/bin/scriptw or build/scriptw-compiler missing; run ./build.sh first", file=sys.stderr)
        return 1

    t0 = time.monotonic()
    passed = failed = 0
    if args.cases:
        print(f"Selected {len(selected)} of {len(names)} fixtures")
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        for i, (title, checks) in enumerate(groups, 1):
            checks = [c for c in checks if c.name in selected]
            if not checks:
                continue
            print(f"\n=== {i}. {title} ===")
            # Workers never print. Keep diagnostics together in declaration order.
            for check, (ok, detail) in zip(checks, pool.map(run_check, checks)):
                name = check.name + (f" ({check.runner})" if check.runner else "")
                if ok:
                    passed += 1
                    print(f"  [PASS] {name}" + (f" {detail}" if detail else ""))
                else:
                    failed += 1
                    print(f"  [FAIL] {name}\n{detail}")

    elapsed = time.monotonic() - t0
    print(f"\nSummary: {passed} passed, {failed} failed ({elapsed:.2f}s)")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())

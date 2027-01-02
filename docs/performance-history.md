# Scriptw performance measurements

These results, the older ones from [PR #57](https://github.com/mewhhaha/scriptw/pull/57), describe specific compiler revisions. Each section gives its own baseline and workload. Machine load and measurement methods vary across runs.

## Arguments that are handed on after `1cad5e03c`

Instructions per call, counted with Callgrind, loop and caller included. Times are the median change over nine adjacent pairs of runs on a shared four-core Linux x64 machine. Both versions use `wtime-aot` from main with [wtime #180](https://github.com/mewhhaha/wtime/pull/180):

| Call | Instructions | Time |
|---|---:|---:|
| `function () { return f.apply(this, arguments) }` | 1,259 → 546 | −56% |
| `function (...args) { return f.apply(this, args) }` | 1,053 → 544 | −43% |
| `(...n) => Math.max(...n)` | 1,093 → 670 | −39% |
| `(...args) => { before(); const r = f(...args); after(); return r }` | 922 → 509 | −28% |
| `(a, ...rest) => rest.length ? a + rest[0] : a` | 559 → 378 | −24% |
| `(...args) => f(...bound, ...args)` | 987 → 744 | −15% |
| `(...args) => f(x, ...args)` | 860 → 617 | −11% |
| `for (const f of listeners) f.apply(this, args)` | 1,646 → 1,469 | −12% |

Of 99 programs in the set, four take 1 to 69% fewer instructions and none takes 1% more. An event emitter takes 22% less time. React renders stay within 0.4%.

- A rest parameter or `arguments` that a function only hands on or reads makes no list. Calls with `...args`, `f.apply(receiver, args)`, `Reflect.apply(f, receiver, args)`, `[x, ...args]`, `args.length` and `args[i]` read the arguments of the function again. A method named `apply` that is not the builtin one gets a real list, and so do reads beyond the end.
- `f.apply(receiver, array)` copies a plain array of up to 32 items to the argument stack without the general way through the builtin.

## Regular expressions, small methods and numbers as text after `6522d0ba9`

Instructions of a whole native run in millions, counted with Callgrind, as in the section below. Times are the median change over nine adjacent pairs of runs on a shared four-core Linux x64 machine. Both versions use `wtime-aot` from main with [wtime #180](https://github.com/mewhhaha/wtime/pull/180):

| Program | Instructions | Time |
|---|---:|---:|
| `/fox/.test(text)` | 60.4 → 21.6 | −68% |
| `"" + i`, `String(i)` | 9.8 → 4.4 | −67% |
| `text.match(/q(u)/)` | 59.2 → 30.4 | −55% |
| `replace` and searches in texts | 6.8 → 4.8 | −28% |
| Escaping HTML with `replace` | 8.1 → 5.8 | −31% |
| Async functions in a loop | 6.6 → 5.6 | −13% |
| Errors thrown and caught | 2.7 → 2.3 | −28% |
| Dates | 3.6 → 3.2 | −8% |
| Inheritance | 21.6 → 19.9 | −16% |
| Small methods of a class | 32.2 → 27.7 | −25% |
| Richards | 298.5 → 259.8 | −10% |
| A counter with one method | 1.9 → 1.3 | −6% |
| `view.set(other)` | 2,728 → 1,339 | −51% |
| `"" + array` | 6,375 → 2,478 | −54% |
| Ten nested async functions, as in a middleware chain | 85.4 → 74.7 | |

Of 99 programs in the set, 28 take at least 3% fewer instructions, and none takes 1% more. One React Router render takes 4,642,000 instructions instead of 4,913,000, and another React page 4,742,000 instead of 5,072,000.

As a worker in dd, the React Router page needs 6.5% less CPU per request (2,277 → 2,121 µs, 16 connections, median of six alternating pairs of runs, without the last three changes below).

- A `RegExp` literal is compiled to a Wasm function of its own that reads the bytes of an ASCII text. Other texts, patterns with parts it doesn't know (look-behind, back references, the `v` flag, `u` together with `i`) and matches that take too many steps go to the interpreter for patterns, which still defines every result.
- Whole numbers below 10^8 become text with a few multiplications, all digits at once. `"" + x`, `x + ""` and a template with one part only make the text of `x`.
- An ordinary array becomes text without looking up `Symbol.toPrimitive`, `valueOf` and `toString`.
- `byteLength`, `view.set(other)` and the `prototype` of a constructor are read without the general property lookup.
- A promise keeps its first reaction in itself, and makes a list only for a second one. An async function has one block of memory for its task, its request and its frame. `await` of a value that is no object doesn't run the steps for thenables.
- Method calls on objects with more properties than a layout holds remember the method, too.
- Several accesses to fields of the same `this` or local test only once whether it is an object, even with calls and loops in between, as long as the local keeps its value.
- `a === b || c` as a value no longer keeps and tests the boolean again. `(x & 4) !== 0` tests the bits without making a number.
- If the program stores only one function under a name, `o.name(x)` has its body in place, when that is small, behind a test whether the method of this object is that function. Captured bindings come from the function that the test found. Accesses to fields enter the trace frame only where they leave the fast path.
- Small programs carry 1 KB more Wasm, programs with many small methods up to 3 KB, and the page of the React Router app stays the same size.

## Conditions, `for...in` and function starts after `079c7b993`

Instructions of a whole native run in millions, counted with Callgrind, as in the section below. Times are the median change over nine adjacent pairs of runs on a shared four-core Linux x64 machine. Both versions use `wtime-aot` from main with [wtime #180](https://github.com/mewhhaha/wtime/pull/180):

| Program | Instructions | Time |
|---|---:|---:|
| `for...in` over objects | 5.8 → 2.3 | −65% |
| B-tree | 11.1 → 8.6 | −27% |
| `f.call(…)` | 13.7 → 11.5 | −22% |
| Splitting texts | 8.4 → 7.1 | −18% |
| Richards | 319.1 → 298.5 | −10% |
| Sieve | 37.5 → 33.8 | −4% |
| Hash table | 5.4 → 4.6 | −1% |
| Fibonacci | 8.3 → 7.4 | level |
| `toFixed` | 21.3 → 14.1 | |
| `toUpperCase` | 10.8 → 9.4 | |

Of 99 programs in the set, 45 take at least 5% fewer instructions. The largest loss is 2.7%.

One React Router render takes 4,913,000 instructions instead of 10,605,000, and another React page 5,072,000 instead of 5,801,000. React collects its page with `push: c => (c !== null && (html += c), true)`. That copied the whole page for every piece, because only an append that was a statement of its own grew the text in place.

As a worker in dd, the React Router page needs 4.6% less CPU per request (2,538 → 2,440 µs, 16 connections, median of four alternating pairs of runs). Rendering is only an eighth of that page. Routing, streams, storage and the server are the rest.

- Expressions whose value nobody uses, such as `a && b()` as a statement, the parts of `a, b, c`, and both sides of `a ? b() : c()`, compile like `if` statements. Texts grow in place there as well.
- `!0` and `!1` are constants.
- A function no longer catches every exception only to correct the depth of calls. Whoever catches an exception restores it.
- A loop saves only the variables that are read later before it may collect garbage. Until now it saved all of them, and therefore every function with a loop cleared all of its variables first.
- `for...in` reads the names of a compact object from its layout. `o[k]` and `hasOwnProperty(k)` inside the loop use the place of the current name.
- Method calls on texts, numbers, arrays, functions and regular expressions remember the method they found.
- `o["name" + i] = x` with a name the program contains, and `push` methods that objects define themselves, use the same caches as `o.name = x`.
- Small programs carry 1.5 KB more Wasm. The React page carries 106 KB less, 3.78 MB instead of 3.89.

## Methods, `switch`, typed arrays and sorting after `7b9de0ad1`

Instructions of a whole native run in millions, counted with Callgrind, as in the section below. Times are the best of several rounds in µs on a shared four-core Linux x64 machine, next to Node 24 and to Node 24 with its optimizing compilers off. Both versions use `wtime-aot` v0.18.63:

| Program | Instructions | Time | Node | Node, baseline code |
|---|---:|---:|---:|---:|
| `array.indexOf(x)` | 22.3 → 9.0 | 484 → 179 | 83 | 310 |
| Richards | 499 → 330 | 12,309 → 6,453 | 1,275 | 26,418 |
| `Uint8Array` and `DataView` | 23.2 → 12.6 | 469 → 287 | 112 | 1,232 |
| Typed arrays | 11.7 → 6.7 | 280 → 150 | 33 | 1,090 |
| Sieve | 78.5 → 46.2 | 1,669 → 1,086 | 357 | 2,296 |
| Functions that share a variable | 15.0 → 9.7 | 351 → 197 | 56 | 727 |
| Sort numbers | 32.9 → 21.3 | 592 → 509 | 584 | 567 |
| Calls through prototypes | 52.9 → 35.0 | 1,084 → 795 | 88 | 1,935 |
| Binary trees | 17.0 → 11.4 | 367 → 241 | 73 | 431 |
| `%` in a loop | 5.3 → 3.6 | 173 → 162 | 60 | 222 |
| Inheritance | 27.7 → 22.2 | 896 → 732 | 98 | 685 |

Of 99 programs in the set, 50 take at least 5% fewer instructions. Three take 7 to 9% more: async functions, numbers joined to texts, and a `switch` with many cases. [wtime #180](https://github.com/mewhhaha/wtime/pull/180) takes that back. The rest stay within 4%.

One React Router render takes 5,688,000 instructions instead of 6,255,000, and 15% less time. Another React page takes 6.5% fewer instructions and 8% less time.

- A method call compares the layout of its receiver with the one seen last, and enters the method without looking it up. The same test passes the arguments in registers.
- A `switch` on texts or whole numbers finds its case with one lookup in a table, and jumps there. Cases that run code, and functions that wait or yield, keep comparing one by one.
- `new` enters the constructor directly, and writes of several fields in a row test the layout once.
- Small builtins such as `indexOf`, `slice`, `pop` and `call` run without the general entry for builtins.
- Sorting with a plain comparison such as `(a, b) => a - b` compares the numbers itself, and other comparison functions are entered directly.
- Typed arrays keep their direct reads and writes when the key is any expression. Variables that a closure only reads are loaded once before a loop.
- `%` of a whole number by a literal stays an integer operation, which the native compiler turns into a multiplication. A remainder used as an index never becomes a float.
- Every program carries 8 to 13 KB more Wasm, and the React page 17 KB of 3.9 MB. A `switch` with thousands of cases compiles in time that grows with their square: 1.5 s for 3,000.

## Counters, growing texts and wide characters after `03c5e19ce`

Instructions of a whole native run in millions, counted with Callgrind, as in the section below. Times are the best of several rounds in µs on a shared four-core Linux x64 machine, next to Node 24 and to Node 24 with its optimizing compilers off. Both versions use `wtime-aot` v0.18.62:

| Program | Instructions | Time | Node | Node, baseline code |
|---|---:|---:|---:|---:|
| Build HTML on a property | 63.5 → 16.6 | 1,748 → 458 | 108 | 516 |
| Typed arrays | 18.5 → 11.4 | 363 → 226 | 34 | 953 |
| `%` in a loop | 6.6 → 5.0 | 312 → 305 | 77 | 201 |
| `switch` on numbers | 2.5 → 1.9 | 49 → 42 | 8 | 133 |
| `switch` on characters | 3.0 → 2.5 | 111 → 91 | 26 | 223 |
| Arrays of numbers | 17.0 → 14.7 | 574 → 436 | 128 | 1,168 |
| Richards | 518 → 497 | 12,857 → 12,327 | 1,297 | 26,481 |

Of 92 programs in the set, 13 take at least 5% fewer instructions. The largest loss is 3.6%, in a program that joins short texts. One React Router render stays level (6,241,000 → 6,245,000 instructions), and so does the React Server Components page. Every program carries about 2 KB more Wasm.

Some common code took time that grew with the square of the input. Times in ms for 64,000 steps:

| Code | Before | After | Node |
|---|---:|---:|---:|
| `t += x; if (t.length > n)` with wide characters, 16,000 steps | 2,101 | 1.2 | 0.9 |
| `charCodeAt` in two texts with wide characters by turns | 13,063 | 2.3 | 0.4 |
| `t = row(t, i)` with a function that appends | 11,881 | 3.5 | 6.6 |
| `t += x; t[t.length - 1]` | 431 | 0.9 | 262 |
| `list.reduce((s, x) => s + x + ",", "")` | out of memory | 4.8 | 3.2 |

- Locals that hold only whole numbers, such as loop counters, are kept as integers. Comparisons, indexes and bit operators use them without a conversion or a check.
- The operands of `&&` and `||` in a condition jump to where the statement goes on. They no longer compute a value that is tested again.
- Before a loop that reads `t.charCodeAt(i)` or `a[i]`, the compiled code looks at the text or typed array once. Detached buffers and changed prototypes end that view.
- Texts with wide characters remember the place of every 512th unit for the four texts used last, and joined texts add their known lengths.
- A text that a local variable holds alone grows in place also when it is read in between, passed to a small function or returned by it.
- `array.push(x)`, stores behind the last element and into holes, and `new Array(n)` of up to 4 million elements stay on the direct path.
- Texts that grow inside array elements, dictionaries and maps are still copied at each step: 64,000 steps take 1 to 4 s, 4,000 take 4 to 10 ms.
- [wtime #177](https://github.com/mewhhaha/wtime/pull/177) makes conversions from integers to doubles independent of earlier work. With it `%` in a loop takes 43% less time, arrays of numbers 25% and hashes of bytes 23%.

## Small functions, typed arrays and async functions after `2e4b0bbf0`

Instructions of a whole native run in millions, counted with Callgrind, as in the section below. Times are the best of several rounds in µs on a shared four-core Linux x64 machine, next to Node 24 and to Node 24 with its optimizing compilers off. Both versions use `wtime-aot` v0.18.62 for the times:

| Program | Instructions | Time | Node | Node, baseline code |
|---|---:|---:|---:|---:|
| Hash of numbers with a small `rotl` | 18.0 → 5.3 | 1,468 → 449 | 75 | 2,336 |
| `f.call(...)` | 47.5 → 16.6 | 1,209 → 420 | 98 | 504 |
| Small arrow functions | 18.8 → 10.4 | 718 → 424 | 95 | 1,130 |
| Typed arrays | 31.5 → 18.5 | 759 → 451 | 27 | 1,207 |
| `Uint8Array` and `DataView` | 38.1 → 24.0 | 926 → 619 | 119 | 1,310 |
| `switch` on characters | 3.8 → 2.5 | 92 → 62 | 8 | 132 |
| Async functions | 9.5 → 6.5 | 307 → 217 | 86 | 166 |
| `object.count += 1` | 3.6 → 2.8 | 82 → 61 | 3 | 146 |
| Richards | 575 → 518 | 13,044 → 12,410 | 1,026 | 26,083 |
| Build HTML on a property | 72.8 → 63.5 | 1,819 → 1,756 | 99 | 435 |

Of 92 programs in the set, 25 take at least 5% fewer instructions, and one takes 12% more because it happens to collect once more. The rest stay within 3%.

React pages do not gain. One React Router render takes 1.6% fewer instructions, and as workers in dd the pages serve as many requests as before, within the noise of 3%. Of the handler programs in [#73](https://github.com/mewhhaha/scriptw/issues/73), middleware still takes 1.4 times as long as on Node 26. Router is level, and query takes 0.36 times as long.

- A call through a `const` or a declared function that nobody reassigns builds small bodies in place, up to 24 operations. Errors thrown there still name the inner function in their stack.
- `f.call(...)` goes straight to the function without the builtin in between.
- Elements and lengths of typed arrays are read in the compiled code. `text[i]` on plain ASCII text uses the shared one-letter texts.
- Long texts are marked for the collector as memory without pointers, so it does not look through them.
- `object.count += 1` and similar updates use one cache entry for the read and the write.
- `await` and `yield` jump to the place where the function stopped, and a promise that gets a plain value has a short path.
- The pinned `wtime-aot` is v0.18.62. Programs compiled with v0.18.61 stopped with "Trap: out of bounds" after 262,144 caught errors.
- Small programs grow by 0.3 to 1.7 KB of Wasm, the React page by 27 KB of 3.8 MB.

## Small programs, generators and built-in methods after `4960586f8`

Programs of a kind each, next to the React page. Instructions of a whole native run in millions, counted with Callgrind. Times are the best of several rounds in ms on a shared four-core Linux x64 machine, next to Node 24 and to Node 24 with its optimizing compilers off:

| Program | Instructions | Time | Node | Node, baseline code |
|---|---:|---:|---:|---:|
| Append to a string that a closure holds | 1,084 → 9 | 47.7 → 0.49 | 0.09 | 0.21 |
| `[...list, x]` and `f(...list)` | 89 → 20 | 4.1 → 0.70 | 0.31 | 0.41 |
| Generators in `for...of` | 28 → 6.8 | 0.82 → 0.19 | 0.15 | 0.35 |
| `Map` with text keys | 45 → 12 | 1.26 → 0.30 | 0.10 | 0.50 |
| Richards | 1,741 → 575 | 22.0 → 17.2 | 1.3 | 26.5 |
| Calls through prototypes | 124 → 54 | 2.3 → 1.4 | 0.10 | 2.5 |
| Hash of bytes | 47 → 18 | 3.3 → 1.5 | 0.08 | 2.4 |
| N-body | 38 → 16 | 1.00 → 0.57 | 0.12 | 3.3 |
| `for...in` | 11 → 6.2 | 0.30 → 0.16 | 0.02 | 0.10 |
| Fibonacci | 12.2 → 8.6 | 0.32 → 0.26 | 0.13 | 0.63 |
| Matrix product | 20 → 17 | 0.50 → 0.45 | 0.13 | 1.5 |
| JSON | 2.3 → 2.2 | 0.06 → 0.05 | 0.14 | 0.15 |

One React Router render takes 6,359,000 instructions instead of 7,569,000. The same pages as workers in dd, 16 connections, median of three interleaved runs:

| Page | Requests/s | CPU time per request, µs |
|---|---:|---:|
| React Router | 946 → 1,082 | 2,929 → 2,493 |
| React Server Components, document | 450 → 497 | 6,376 → 5,858 |
| React Server Components, Flight data | 1,424 → 1,522 | 1,897 → 1,740 |
| Solid | 4,937 → 5,283 | 478 → 442 |

- A tree of number operations computes in `f64` or `i32` throughout, and tests its operands once. Only a result that leaves the tree becomes a JavaScript value.
- `text += more` grows the text in place on properties and on variables that closures share, as it did on locals.
- Generators in `for...of`, spreads and destructuring step without a result object each time, and `yield` jumps straight to its block.
- Parameters in `...args` that only go on to another call are passed on without an array. `bind`, `apply`, `Object.assign`, `Object.entries` and private members have short paths for ordinary objects.
- `split`, `match` and letter case of plain ASCII text work a run at a time. Patterns keep two places each among the compiled ones, because those that shared a place compiled each other away.
- Programs that are embedded as libraries run the same number and call passes as standalone ones. The compiler no longer crashes on large programs there.
- Every program carries 2 to 11 KB more runtime. The smallest one grows from 161 to 166 KB of Wasm.

## Property reads, calls and allocation after `48e77c8b3`

Measured on one server render of a React Router page. Instructions are counted with Callgrind, because times on a shared machine move by 20%. Times are the median and fastest of 15 interleaved runs on a shared four-core Linux x64 machine:

| | `48e77c8b3` | This version |
|---|---:|---:|
| Instructions per render | 9,224,000 | 7,569,000 |
| Time per render, µs | 1,017 / 810 | 895 / 780 |
| Program, bytes of Wasm | 3,981,477 | 3,970,140 |

The same pages as workers in dd, 16 connections, median of five interleaved runs:

| Page | Requests/s | CPU time per request, µs |
|---|---:|---:|
| React Router | 769 → 853 | 3,550 → 3,283 |
| React Server Components, document | 360 → 401 | 7,889 → 7,229 |
| React Server Components, Flight data | 1,133 → 1,297 | 2,365 → 2,094 |

- One table remembers whole reads of a name: receiver layout and prototype to value, or that the name is missing. It serves compact objects, tables, arrays, functions and strings alike, and is emptied by each collection. `"name" in object` uses it too and no longer turns a compact object into a table.
- A call to an ordinary function or builtin goes straight to its body. A table of builtins says which ones need the checks in between.
- `typeof x === "name"` tests the tag of `x` instead of comparing text.
- Programs share up to 64 KB of object layouts instead of 16 KB. Objects that came after the limit were slow tables.
- Small allocations have a short path of their own, and the collector tests four words at once.

## Regular expressions, dictionaries and sorting after `82269f139`

Found by running a shop, a social site, a chat, a blog and page view analytics as workers in dd. Best of seven runs per operation in µs, on a shared four-core Linux x64 machine:

| Operation | `82269f139` | This version |
|---|---:|---:|
| Sort 50 names with `localeCompare` | 1,277 | 33 |
| Escape 780 characters of HTML with `replace` and a callback | 93 | 23 |
| Three Markdown replacements with groups in 1,220 characters | 92 | 37 |
| Parse 60 JSON dictionaries of 40 keys | 240 | 103 |
| Find a browser in a user agent with `exec` | 1.2 | 0.8 |
| Reject a user agent with `/bot\|crawl\|spider/i` | 1.7 | 1.4 |

- `exec`, `test` and `replace` with an unchanged `RegExp` search and build their result without going through the observable steps of the specification. Legacy properties such as `RegExp.$1` are computed when a program reads them.
- An object after a JSON dictionary starts with room and an index for as many keys as the last one had. The table of known keys has 1,024 places instead of 32, and property names are hashed a word at a time.
- `localeCompare` without locales or options compares directly, and ASCII text needs no sort keys.

## `Date` and old data in large heaps after `97296febf`

A program that uses `Date` now contains Intl or Temporal only when it can reach them. The compiler follows each date value and keeps both when one flows into code it cannot see through, or when a locale method is called. `print(new Date(0).toISOString())` shrinks from 1,872,598 to 155,567 bytes of Wasm and from 2,328,930 to 264,654 bytes as a native program. Its compile time falls from 166 to 52 ms and its run time from 0.36 to 0.24 ms.

Native programs keep the dense start of a large heap between full collections. A collection scans that part for pointers into the rest, 16 bytes at a time, instead of tracing it. A full collection runs once the heap has doubled.

CPU time (user and system) of a native process in ms, median and lowest of 15 interleaved runs on a shared four-core Linux x64 machine:

| Program | `d0372d2c` | `97296febf` | This version |
|---|---:|---:|---:|
| 180,000 live records | 260 / 210 | 270 / 250 | 220 / 180 |
| 200,000 live records | 280 / 220 | 290 / 240 | 250 / 220 |
| 230,000 live records | 340 / 270 | 350 / 280 | 340 / 280 |
| 300,000 live records | 460 / 420 | 420 / 380 | 380 / 290 |
| records and strings | 220 / 140 | 210 / 170 | 220 / 150 |
| grid of arrays | 910 / 870 | 940 / 890 | 960 / 900 |
| counts in a `Map` | 350 / 320 | 350 / 320 | 360 / 330 |
| text replacement | 270 / 240 | 270 / 220 | 260 / 240 |

Peak memory stays within a few percent, except for text replacement (29 to 38 or 42 MB). CPU time is counted in steps of 10 ms.

An embedded instance now does the same. Before, its old generation ended at 2 MiB. This worker keeps records between requests and builds about 1.5 KB of HTML and JSON per request from 60 of them. 6,000 requests each, times in µs:

| Records kept | Memory, MB | Median request | Median pause | Time in collections |
|---|---:|---:|---:|---:|
| 0 | 2.4 → 2.4 | 147 → 144 | 430 → 420 | 5.4% → 5.4% |
| 2,000 | 5.1 → 5.9 | 152 → 165 | 2,420 → 2,060 | 13.7% → 11.0% |
| 20,000 | 14.1 → 15.2 | 174 → 173 | 9,540 → 6,120 | 22.1% → 15.1% |
| 100,000 | 35.0 → 36.4 | 182 → 173 | 50,090 → 14,700 | 58.3% → 31.5% |

Every sixteenth collection is still a full one and takes as long as before.

## Size, memory and collections at `00c617c12`

Large tables and function source text are copied into memory on first use. Programs with classes keep only the runtime services they can reach, and instances share object shapes. Built-in functions and function properties are made on first use. Loops start a collection after one to four MiB of new data, depending on how much is alive, or after half the heap when that is more. A property table entry takes 24 bytes instead of 40.

Compared with `d0372d2c`. Times are for a whole native process on a shared four-core Linux x64 machine. Each cell takes the lowest value from three interleaved rounds of five runs: the best median, then the fastest run. Memory is the peak resident size of the process.

| Program | Wasm bytes | Median, ms | Fastest, ms | Peak memory, KB |
|---|---:|---:|---:|---:|
| tree (class instances) | 1,874,930 → 148,710 | 654 → 138 | 612 → 123 | 16,296 → 7,312 |
| num (number loops) | 777,270 → 144,175 | 65.2 → 67.2 | 58.7 → 59.1 | 3,176 → 1,668 |
| async (promises) | 158,904 → 158,681 | 46.5 → 32.4 | 35.2 → 31.4 | 8,608 → 2,336 |
| dyn (computed properties) | 150,668 → 153,363 | 182 → 138 | 133 → 134 | 4,496 → 1,500 |
| strs (strings and a Map) | 177,389 → 180,129 | 73.6 → 72.4 | 64.9 → 70.9 | 7,600 → 7,220 |
| live (200,000 live records) | 792,965 → 161,511 | 363 → 378 | 302 → 349 | 62,724 → 60,448 |
| edge-html | 832,442 → 201,043 | 0.98 → 0.62 | 0.92 → 0.50 | 1,744 → 1,368 |
| edge-json-api | 258,924 → 258,487 | 0.58 → 0.58 | 0.35 → 0.38 | 1,372 → 1,372 |

The `live` program is slower because its collections fall at other moments. In a separate comparison of the collection limit alone, seven record counts from 120,000 to 300,000 gave a faster median at five of them (2% to 12%) and a slower one at 180,000 and 200,000 (15% to 23%). `strs` may be a few percent slower.

An embedded instance of a minimal program takes 162 KB of resident memory instead of 258 KB. For a program with a class, linear memory falls from 1,966,080 to 327,680 bytes and instantiation from 670 to 201 µs. At that commit, a program that uses `Date` still contains all of Intl and Temporal (1,877,979 bytes of Wasm), but its linear memory falls from 1,966,080 to 393,216 bytes.

## Objects and collections at `be1bd3178`

Literal objects share keys and keep values inline. A new string key can use a spare slot. Descriptor operations expand the record, including an index when the table needs it. Small arrays and their elements share one allocation. Dense iterations recheck the backing store and indexed properties after callbacks. Methods and arrows initialize their name and length descriptors together.

Compared with `08cf41945` using [the object benchmark](https://github.com/mewhhaha/scriptw/blob/be1bd3178/tests/bench_objects.py). Each row uses the geometric mean of three per-CPU medians of 20 interleaved pairs after two warmups, with process CPU time including startup and output. Every output was checked against Node. The two API workloads each run 400 complete CPU-only batches and exclude networking. The machine was shared. Small differences are noisy.

| Workload | Previous CPU, ms | Current CPU, ms | Change |
|---|---:|---:|---:|
| edge-json-api.js | 22.466 | 20.625 | -8.2% |
| edge-nested-result.js | 35.155 | 30.145 | -14.3% |
| records | 2.551 | 1.848 | -27.6% |
| computed-key | 4.312 | 3.430 | -20.4% |
| enumerate | 1.996 | 1.503 | -24.7% |
| freeze | 1.544 | 1.176 | -23.8% |
| descriptor | 3.389 | 3.401 | +0.4% |
| callbacks | 17.969 | 11.901 | -33.8% |
| find | 12.635 | 8.532 | -32.5% |
| slice | 3.649 | 3.452 | -5.4% |
| grow-array | 5.053 | 4.773 | -5.5% |
| closures | 4.729 | 3.531 | -25.3% |
| extend-1 | 4.163 | 3.643 | -12.5% |
| extend-2 | 6.507 | 3.872 | -40.5% |
| extend-3 | 4.451 | 4.003 | -10.1% |
| extend-4 | 7.617 | 4.265 | -44.0% |
| extend-5 | 5.052 | 4.434 | -12.2% |
| extend-7 | 5.649 | 4.924 | -12.8% |
| extend-8 | 9.337 | 5.465 | -41.5% |
| extend-12 | 6.975 | 7.245 | +3.9% |
| extend-16 | 16.515 | 8.428 | -49.0% |

Separate allocation counters in instrumented WASI builds measured 38.19 → 28.08 MB requested for the order API and 58.31 → 43.93 MB for nested results. These are cumulative payload bytes before alignment and GC headers, including startup. They do not measure peak memory. Timing used uninstrumented release builds.

Across six archived apps, geometric means changed from 4.98 to 4.81 ms for a CLI build and from 64.40 to 58.12 µs per warm iteration. Wasm size changed from 161,297 to 160,387 bytes and native size from 328,053 to 327,182 bytes. Shared-machine wall timings vary with load.
The paired React Router run used the same Vite worker and DD checkout `e211adcd6`. Across five measured build pairs, median CPU time to compile it to Wasm changed from 180.75 to 176.36 ms. The worker shrank from 6,144,054 to 6,073,159 Wasm bytes. After 64 requests per instance, linear memory was 14,811,136 → 14,286,848 bytes. Warm median render CPU times were 2.273 → 2.234 ms for RSC and 15.842 → 15.477 ms for HTML. These small timing differences are less conclusive than the size measurements.

Set `PREVIOUS` to the earlier release launcher, `DD` to the DD checkout and `WORKER` to its built worker.js file.

```sh
for cpu in 5 7 11
do
  python3 tests/bench_objects.py --previous "$PREVIOUS" --cpu "$cpu" --rounds 20 --json "build/objects/data$cpu.json"
done
python3 tests/bench_standalone.py --previous "$PREVIOUS" --rounds 11 --native-rounds 7
python3 tests/test_react.py --dd "$DD" --worker "$WORKER" --rounds 32 --build-rounds 5 --previous "$PREVIOUS"
```

## JSON performance at `08cf41945`

The parser accumulates digits during syntax validation, corrects the final rounding for short decimal inputs and shares validated key strings within a parse. Each object gets fresh storage. The decoder copies raw text after escapes and still combines escaped and raw surrogate pairs. The formatter uses the binary64 rounding interval for fixed-point decimals and keeps the general algorithm for exponent notation and exceptional boundaries. Plain arrays and data objects can stream into one buffer. Accessors, proxy traps, `toJSON`, replacers and cycles retain the observable traversal.

[JSON benchmark](https://github.com/mewhhaha/scriptw/blob/08cf41945/tests/bench_json.py) results compare `6806c6b37` with `08cf41945`. These are Linux x64 median child CPU milliseconds for a whole process over 14 interleaved pairs after two warmups per version, with the same native launcher, backend and logical CPU. Each output was checked against Node. Compare columns within a row because iteration counts vary. The prices case uses hundredths and the fractions case uses sevenths. The two edge rows run 400 complete CPU-only API batches, excluding network I/O.

| Workload | Previous CPU, ms | Current CPU, ms | Speedup |
|---|---:|---:|---:|
| parse-integers | 21.033 | 8.412 | 2.50× |
| stringify-integers | 18.337 | 12.145 | 1.51× |
| parse-prices | 5.060 | 2.044 | 2.48× |
| stringify-prices | 44.654 | 3.496 | 12.77× |
| parse-fractions | 26.720 | 0.912 | 29.30× |
| stringify-fractions | 43.554 | 1.598 | 27.26× |
| parse-line-items | 8.679 | 4.614 | 1.88× |
| stringify-line-items | 35.224 | 7.146 | 4.93× |
| parse-rows | 15.767 | 8.245 | 1.91× |
| stringify-rows | 20.026 | 12.864 | 1.56× |
| parse-nested | 10.659 | 7.090 | 1.50× |
| stringify-nested | 13.481 | 8.621 | 1.56× |
| parse-wide | 9.239 | 6.417 | 1.44× |
| stringify-wide | 6.000 | 4.467 | 1.34× |
| parse-escaped | 7.415 | 6.498 | 1.14× |
| stringify-escaped | 8.681 | 8.565 | 1.01× |
| parse-small | 16.249 | 12.784 | 1.27× |
| stringify-small | 21.205 | 15.930 | 1.33× |
| edge-json-api.js | 39.734 | 38.543 | 1.03× |
| edge-nested-result.js | 63.956 | 56.671 | 1.13× |
| **parse geometric mean** | 11.853 | 5.080 | **2.33×** |
| **stringify geometric mean** | 19.317 | 6.840 | **2.82×** |

The order API varied under load. A separate repeat on three logical CPUs used 40 interleaved pairs per CPU for each complete handler. The table shows median CPU time per process, with reductions measured against the previous build.

| CPU | Workload | Previous, ms | Current, ms | CPU saved |
|---:|---|---:|---:|---:|
| 5 | edge-json-api.js | 40.969 | 37.970 | 7.3% |
| 5 | edge-nested-result.js | 66.241 | 59.651 | 9.9% |
| 7 | edge-json-api.js | 28.317 | 23.152 | 18.2% |
| 7 | edge-nested-result.js | 58.386 | 50.948 | 12.7% |
| 11 | edge-json-api.js | 28.070 | 25.859 | 7.9% |
| 11 | edge-nested-result.js | 63.241 | 51.669 | 18.3% |

A separate diagnostic used predecoded inputs and serialized only the last responses, checking final output against Node. It still took 74% of the original CPU time for the order API and 59% for nested results (median of 20 runs per variant on CPU 11). This changed how objects, errors and responses were allocated. It illustrates the cost of the rest of the handlers and is excluded from all speedup figures.

Across six archived apps, geometric mean Wasm size changed from 159,827 to 161,297 bytes and native size from 325,089 to 328,053 bytes. Median CLI build wall times averaged 6.98 → 7.24 ms geometrically on a shared machine. The build timings are noisy and do not establish a compiler speedup. The React worker grew from 6,142,604 to 6,144,054 Wasm bytes.

```sh
python3 tests/bench_json.py --previous "$PREVIOUS" --cpu 5 --rounds 14 --json build/json-times.json
python3 tests/bench_standalone.py --previous "$PREVIOUS" --rounds 11 --native-rounds 7
```

## Compiler scaling and property access at `6806c6b37`

Name lookup now indexes visible bindings by atom. Closure resolution and lowering visit each function's own captures and bindings. Wasm output shares common tagged constants, call setup and frame bookkeeping. Direct entries are emitted only for potential direct callees. The runtime skips descriptor allocation for ordinary property checks, avoids unnecessary visited sets in enumeration and handles numeric typed-array indices directly.

**React Router on DD.** Paired Linux x64 measurements use an unchanged Vite worker from DD `e211adcd6` (SHA-256 `8fd1fa792bf387fe291a8bdd13c17e332733cf67103a95bbe9b5ee973e901f32`). Five timed builds per version after warmup and 63 warm calls per route, alternating order. Wall times include scheduling delays on a busy machine. CPU sums the compiler and child threads for builds and measures process time for requests.

| Metric | `102365bfe` | `6806c6b37` | Change |
|---|---:|---:|---:|
| Embedded JS to Wasm, ms wall | 385.463 | 182.557 | -52.6% |
| Embedded JS to Wasm, ms CPU | 378.875 | 176.400 | -53.4% |
| JS to native library, ms wall | 590.212 | 354.077 | -40.0% |
| JS to native library, ms CPU | 1858.476 | 1481.098 | -20.3% |
| Warm Flight, ms wall | 4.205 | 2.475 | -41.1% |
| Warm Flight, ms CPU | 4.164 | 2.464 | -40.8% |
| Warm HTML, ms wall | 23.878 | 15.865 | -33.6% |
| Warm HTML, ms CPU | 23.503 | 15.781 | -32.9% |
| Wasm bytes | 7,397,598 | 6,142,604 | -17.0% |
| Native library bytes | 13,320,856 | 12,198,552 | -8.4% |
| Linear memory after 128 requests, bytes | 20,054,016 | 14,548,992 | -27.5% |

The [integration test](https://github.com/mewhhaha/scriptw/blob/6806c6b37/tests/test_react.py) checked both routes on native and portable WASI. Both embedded builds matched all 128 Node responses per build, including status, content type, request count and full body after normalizing displayed milliseconds. These serial in-process requests use the same DD web modules and in-memory storage. HTTP transport and external services are excluded.

**Six standalone edge apps.** Geometric means of per-app medians across two runs of the command below, with outputs checked. Both versions used the same native CLI launcher. A clean rebuild from the previous commit reproduced its compiler and launcher byte for byte.

| Metric | `102365bfe` | `6806c6b37` | Change |
|---|---:|---:|---:|
| CLI JS to Wasm, ms | 5.341 | 4.366 | -18.3% |
| JS to native, ms | 23.424 | 22.712 | -3.0% |
| Fresh launch, ms | 0.504 | 0.508 | +0.8% |
| Warm batch, µs | 65.374 | 63.458 | -2.9% |
| Wasm bytes | 161,628 | 159,827 | -1.1% |
| Native bytes | 326,065 | 325,089 | -0.3% |

```sh
python3 tests/test_react.py --dd ../dd --rounds 64 --previous "$PREVIOUS" --build-rounds 5
python3 tests/bench_standalone.py --previous "$PREVIOUS" --rounds 11 --native-rounds 7
```

The two small-app runs varied with machine load. The CLI time reduction ranged from 7% to 23%. A separate CPU-pinned check including startup and 550 batches put the warm workloads within 1% in aggregate. Treat the small runtime differences as inconclusive.

**Focused runtime checks.** Across 15 interleaved x64 native process launches per version with output checked against Node, median CPU time for 10,000 enumerations of three properties using `for...in` and `Object.hasOwn` fell from 32.87 to 3.24 ms (10.1×). Object spread fell from 7.31 to 2.79 ms, `instanceof` from 10.61 to 4.12 ms and one million typed-array reads from 45.86 to 25.35 ms. Recursive Fibonacci (30) rose from 11.57 to 11.90 ms.

**Synthetic scaling check.** A function contains sibling factories of the form `function f0(b) { return c => a+b+c }`, capturing the enclosing parameter `a`. The last factory is called and each version printed 3. Direct embedded compiler CPU medians across seven interleaved pairs were 25.04 → 11.36 ms at 500 factories (2.2×), 242.58 → 30.33 ms at 2,000 factories (8.0×), 806.69 → 49.62 ms at 4,000 factories (16.3×). This measures closure-heavy compiler scaling only.

## Host modules, allocation reuse and Wasm size at `102365bfe`

Use [`--preload`](https://github.com/mewhhaha/scriptw/blob/102365bfe/docs/embedding.md#adding-web-and-edge-apis) for ordered ES module initializers and `--link` for optional typed host functions. Module-local source analysis avoids inferring constructor aliases from unrelated modules with the same identifiers. The runtime reuses sequential UTF-16 reads and recycles similarly sized allocations without searching a long list of smaller blocks. Large allocations round up by less than 1.6% beyond normal alignment. Shorter tag comparisons, packed string records and direct code section emission apply across programs.

On 2026-12-16 on Linux x64, `python3 tests/bench_standalone.py --previous build/react/prev/build/bin/scriptw --rounds 11 --native-rounds 7` checked all six archived standalone workloads. Values are geometric means of per-app medians. A separate 14-pair run pinned to one CPU used 4.8% less child CPU time per batch overall. Shared machine load affected wall times.

| Six standalone apps | `62de06551` | `102365bfe` |
|---|---:|---:|
| CLI JS to Wasm (ms) | 4.255 | 4.132 |
| JS to native (ms) | 20.30 | 19.99 |
| Fresh launch (ms) | 0.464 | 0.477 |
| Warm batch (µs) | 64.30 | 62.04 |
| Wasm (bytes) | 177,460 | 161,628 |
| Native (bytes) | 362,144 | 326,065 |

[React Router check](https://github.com/mewhhaha/scriptw/blob/102365bfe/tests/test_react.py) with [DD's web and URL APIs](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/src) and an unmodified production Vite storefront. `python3 tests/test_react.py --dd /path/to/dd --worker /path/to/worker.js --rounds 64` verified Flight and HTML on native WASI and portable Node WASI. All 128 embedded responses matched Node using the same API sources, including request counters and bodies apart from elapsed milliseconds. Warm embedded medians were 3.83 ms Flight and 22.43 ms HTML. The linked Wasm was 7,397,598 bytes. The serial harness uses in-memory storage, a fixed session, microtasks for timers and two native UTF-8 functions. No separate JS engine renders the Scriptw results. This does not measure DD HTTP latency or production bindings.

For a paired comparison, both revisions used identical explicit side-effect imports through a wrapper because the previous build lacked `--preload`. Five alternating timed compilation pairs and 128 alternating requests per build gave the following medians and final memory sizes.

| Full storefront with common imports | `62de06551` | `102365bfe` |
|---|---:|---:|
| JS to embedded Wasm (ms) | 1,917 | 414 |
| JS to shared library (ms) | 2,069 | 567 |
| Warm Flight (ms) | 4.42 | 4.62 |
| Warm HTML (ms) | 28.80 | 22.53 |
| Wasm (bytes) | 7,579,615 | 7,400,211 |
| Shared library (bytes) | 13,648,536 | 13,324,952 |
| Linear memory after 128 requests (MiB) | 110.69 | 19.13 |

Flight varied across runs. A longer pinned repeat with 256 requests per build measured 8.23 → 7.02 ms for Flight, 68.55 → 39.59 ms for HTML, and 201.63 → 19.13 MiB of linear memory at the end. Memory includes reusable pages.

All 290 regression checks and 17 CLI, linker and embedding tests passed. On 2026-12-16, the pinned Test262 **subset** on Linux x64 with `wtime-aot --baseline` passed 4,299 executions from 2,864 files with 0 failed and 0 unsupported. The exact command was `python3 scripts/run_test262.py --paths language/module-code,language/eval-code,annexB/language/eval-code,built-ins/Function,built-ins/String/prototype/charAt,built-ins/String/prototype/charCodeAt,built-ins/String/prototype/codePointAt,built-ins/String/prototype/at,built-ins/ArrayBuffer,built-ins/DataView,built-ins/WeakRef,built-ins/FinalizationRegistry --both-modes --jobs 6 --timeout 40 --json build/react/final-spec.json`.

## HTTP escaping and flat JSON records at `62de06551`

Compared with `980518196` on Linux x64 on 2026-12-15, the compiler now combines eligible literal `replaceAll` chains behind a check that the original method is still installed. Literal replacements avoid allocating arrays for each match. Flat JSON records with scalar data properties can skip traversal frames when serialization hooks are absent.

| DD loopback POST input | Previous median | Current median | Speedup |
|---|---:|---:|---:|
| 11 bytes | 0.114 ms | 0.110 ms | 1.04× |
| 1,651 bytes | 0.559 ms | 0.137 ms | 4.09× |
| 16,501 bytes | 4.808 ms | 0.346 ms | 13.89× |
| 28,501 bytes, mostly plain text | 4.330 ms | 0.309 ms | 13.99× |
| 33,001 bytes | 9.555 ms | 0.614 ms | 15.56× |

The [DD preview benchmark](https://github.com/mewhhaha/dd/blob/e211adc/tests/bench_scriptw_escape.py) escapes five HTML characters in request text. It runs one native Scriptw thread per server, disables response reuse, varies request bodies and alternates batches. It checks every status and full response body for 96 timed requests per build per size. Save the `3153c35` DD preview binary, build `e211adc` with `./build.sh scriptw-preview`, then run `python3 tests/bench_scriptw_escape.py --previous /path/to/previous/dd_server_scriptw`. All ten DD preview end-to-end suites passed.

Across the six original standalone apps, the geometric mean of warm batch medians went from 69.57 to 65.68 µs (1.06×). CLI JS to Wasm took 4.85 → 4.46 ms and native compilation took 22.32 → 22.02 ms. Wasm size grew 0.49% and native size grew 0.36%. Run `python3 tests/bench_standalone.py --previous build/next10/base/build/bin/scriptw --rounds 9 --native-rounds 7` with the previous build at that path. The earlier 1,000-row HTML renderer showed no repeatable gain (1.43 → 1.55 ms on the repeat). The hybrid React RSC route was slightly slower (7.19 → 7.30 ms on the repeat). It uses Scriptw for the product service and DD's existing renderer with a local serial async-context shim.

Local checks passed for all 289 suite checks, 15 embedding, linker and CLI checks, and 2,400 randomized string cases against Node on both native and portable WASI. The pinned **subset** on 2026-12-15 using `wtime-aot` on Linux x64 passed 858 executions from 431 files, with 0 failed and 0 unsupported. The exact command was `python3 scripts/run_test262.py --paths built-ins/String/prototype/replaceAll,built-ins/String/prototype/replace,built-ins/String/prototype/includes,built-ins/String/prototype/indexOf,built-ins/String/prototype/split,built-ins/JSON/stringify,built-ins/RegExp/prototype/Symbol.replace --both-modes --jobs 6 --timeout 30 --json build/next10/spec.json`.

## Local string appends and loop collection at `980518196`

On 2026-12-15, the new 2,000-row HTML case in `tests/bench_strings.py` took 40.48 → 1.50 ms median native child CPU time compared with `36a0fad38` (27×). Every response matched Node.js. The compiler tracks ownership for discarded local `+=` statements and gives up reuse on ordinary reads and writes. This avoids recopying the entire prefix at every step. Loop collection now records the live end while marking and can reclaim temporary allocations sooner. The host job budget remains unchanged.

| Linux x64, six standalone apps | Rust main `f5d970a78` | Goose `36a0fad38` | Goose `980518196` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 126.31 | 5.29 | 4.62 |
| JS to native (ms) | 146.63 | 24.23 | 23.83 |
| Launch with a batch (ms) | 0.944 | 0.544 | 0.523 |
| Warm batch (µs) | 337.73 | 83.13 | 78.90 |
| Wasm bytes | 253,513 | 176,552 | 176,587 |
| Native bytes | 547,418 | 360,785 | 360,849 |

Geometric means of per-app medians, with manifest checks on all six. Warm throughput improved 1.05× over the preceding Goose build and 4.28× over Rust. The unpinned nested-result median regressed 22.9%. In a separate alternating run pinned to CPU 5, nested results improved 3.8% and the six-app mean fell from 73.60 to 66.61 µs over 16 measured samples per app and variant. Timings on this shared machine varied with load.

```sh
python3 tests/bench_strings.py --previous /path/to/36a0fad38/build/bin/scriptw --cpu 5 --rounds 15
python3 tests/bench_standalone.py --rust build/parity-times/rustmain --previous build/boost/base/build/bin/scriptw --rounds 9 --native-rounds 7
```

Local checks on 2026-12-15 passed typechecking, both builds, 287 suite checks and 15 CLI, embedding and linker tests. Separately, the pinned Test262 subset below ran 1,484 executions from 804 files on Linux x64 via `wtime-aot` baseline. All 1,484 passed with zero failures, unsupported cases or timeouts.

```sh
python3 scripts/run_test262.py --paths language/expressions/compound-assignment,language/expressions/addition,built-ins/WeakRef,built-ins/FinalizationRegistry,built-ins/WeakMap,built-ins/WeakSet --both-modes --jobs 6 --timeout 30 --show-failures 5 --json build/boost/spec.json
```

### DD HTTP verification

The [DD performance branch](https://github.com/mewhhaha/dd/commit/3153c3558921e6ec936590f94953d534f3295a92) pins this compiler. I compared the two compiler revisions in the same DD server at `691e4ab` using one Scriptw thread, native execution required and response reuse disabled. The pinned preview rebuilt byte-for-byte identically to the tested server and passed all 10 end-to-end suites.

An HTTP handler generated 1,000 list items using local string appends with the title supplied by a request header. Median latency over 48 requests per build dropped from 12.04 to 1.13 ms (10.7×). Server CPU per request fell from 11.55 to 1.11 ms. The previous build returned HTTP 500 for 2,000 rows (native trap) and 4,000 rows (fuel exhausted). The new build returned 200 with the expected full bodies for three distinct titles at both sizes. Those failures have no latency ratio.

The hybrid React server component fixture still uses DD's usual renderer and a Scriptw product service. The RSC route changed from 7.71 to 8.35 ms unpinned and 10.70 to 10.38 ms pinned, with no consistent improvement. The checks covered content types, counters, product data and rendering markers. These timings do not establish a general framework speedup.

## Array joins at `36a0fad38`

Numeric and mixed array joins now perform observable element reads and conversions in order, then combine the fragments in a single allocation. The existing dense string path stays in place. Compared with `724d592d2`, four joins of 2,048 values per native process took 21.38 → 0.63 ms CPU for numeric IDs and 25.01 → 0.61 ms for mixed values. The dense string case took 0.41 → 0.39 ms. These are medians from 15 paired runs on Linux x64 on 2026-12-15. `python3 tests/bench_strings.py --previous /path/to/previous/build/bin/scriptw --cpu 7 --rounds 15` checks output against Node.js. The improvement depends on input type and size.

Local verification on 2026-12-15 passed all 285 checks from `tests/run_tests.py` and six embedding tests. Separately, the following pinned Test262 subset using wtime-aot passed 1,544 of 1,544 executions, with zero failures and zero unsupported.

```sh
python3 scripts/run_test262.py --paths built-ins/Array/prototype/join,built-ins/Array/prototype/toLocaleString,built-ins/TypedArray,built-ins/String/prototype/replace --jobs 6 --show-failures 5
```

On 2026-12-15, `ccf48a46f` reduced six-app warm elapsed time by 2.7–3.0% and CPU time by 3.1% across two paired, single-CPU comparisons with `05d075fd2`. HTML and query improved most. On the shared host with unrestricted scheduling, warm time rose 2.7% in the first run and fell 0.8% in the repeat. Compilation to Wasm was quicker in both runs. Native build and launch timings changed direction. Wasm grew 0.15% and native executables grew 0.40%. Both Goose builds used the same local `goosew` (checkout `2ac9298`) and all three variants used the same optimized x64 `wtime-aot` (checkout `6946bfe6`). The reference was the archived release compiler with the Rust tree at `f5d970a78`. All native runs matched the six fixtures in the archived portable manifest on a Linux x64 Ryzen 7 7800X3D.

The first comparison ran under heavy contention. The one-minute load average started at 55.90 and ended at 36.72. Middleware took 65.6% longer and query took 24.0% less time with the new compiler.

| Six archived edge apps | Rust main | Goose `05d075fd2` | Goose `ccf48a46f` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 231.88 | 13.94 | 12.27 |
| Direct Goose compiler (ms) | — | 11.79 | 10.14 |
| JS to native (ms) | 350.69 | 95.34 | 107.31 |
| Wasm bytes | 253,513 | 176,257 | 176,527 |
| Native bytes | 547,418 | 359,316 | 360,753 |
| Fresh launch with one batch (ms) | 3.063 | 2.443 | 2.571 |
| Warm batch (µs) | 658.83 | 213.87 | 219.64 |

The repeat used the same command after the load average fell to 25.87. It ended at 18.57. HTML took 14.7% less time and query took 10.1% less, while JSON API took 28.4% longer.

| Six archived edge apps | Rust main | Goose `05d075fd2` | Goose `ccf48a46f` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 141.40 | 7.12 | 5.60 |
| Direct Goose compiler (ms) | — | 5.08 | 3.88 |
| JS to native (ms) | 174.62 | 29.71 | 27.73 |
| Wasm bytes | 253,513 | 176,257 | 176,527 |
| Native bytes | 547,418 | 359,316 | 360,753 |
| Fresh launch with one batch (ms) | 1.009 | 0.626 | 0.624 |
| Warm batch (µs) | 384.05 | 103.16 | 102.36 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 2.501, 1.553, 1.457 ms respectively. This check ran shortly after the first comparison, while the host was busy. The launch difference was much smaller in the lighter-load repeat.

For a paired comparison, pin both Goose variants to logical CPU 3, rotate the six apps and alternate compiler order on each of 18 rounds. Discard two warm-up rounds. With the same socket timing and output checks, the geometric mean fell from 152.34 to 147.83 µs (3.0% lower). CPU time across the whole process divided by 550 calls fell from 144.18 to 139.67 µs (3.1% lower). The table shows elapsed time on CPU 3.

On logical CPU 6 the same procedure gave 92.37 and 89.86 µs elapsed (2.7% lower) and 94.25 and 91.36 µs CPU time (3.1% lower). Elapsed time improved most on HTML (14.3%) and query (7.8%). JSON API took 2.7% longer, router 2.8% longer, middleware 0.2% longer and nested results 1.3% longer. The differences in absolute time between CPUs illustrate how much the shared host varied.

| App | Previous Goose (µs) | New Goose (µs) | Change |
|---|---:|---:|---:|
| json-api | 152.22 | 156.43 | +2.8% |
| router | 86.55 | 82.33 | -4.9% |
| query | 240.95 | 234.60 | -2.6% |
| middleware | 59.19 | 57.30 | -3.2% |
| html | 283.31 | 248.63 | -12.2% |
| nested-result | 234.81 | 242.49 | +3.3% |

The compiler combines literal ASCII `split` and `join` chains in reverse order so a later substitution also applies to earlier output. It keeps the original calls for changed methods and non-string receivers. Each compiled group covers at most 16 pairs, bounds newly composed data to 4 KiB and reserves a 1 KiB lookup table in linear memory. Only populated entries are serialized. JSON parsing now allocates one destination per escaped string. URI decoding copies ordinary ASCII runs and can return an unchanged input directly. Both decoders share hexadecimal and surrogate handling.

The runtime reserves another 4 KiB for 256 write-once string slots. Strings of one to eight bytes can share storage after a length and byte comparison. A collision uses normal heap allocation. Instrumented builds counted calls to the allocator from the string copy, concatenation, split/join, JSON string decoding and URI helpers for one batch including the final output. These counts exclude other allocations and the size of static storage.

| Application | Previous allocations | New allocations |
|---|---:|---:|
| JSON API | 584 | 41 |
| Router | 407 | 154 |
| Query | 1,176 | 323 |
| Middleware | 226 | 58 |
| HTML | 2,596 | 1,123 |
| Nested results | 504 | 109 |

The focused string benchmark improved in all 12 cases. CPU time dropped 30.6% for plain JSON parsing, 89.6% for escape-heavy JSON, 77.5% for the HTML replacement chain and 15.6–63.1% for URI decoding.

The tables give geometric means of per-app medians on Linux x64. [Methods, previous measurements and per-app results](https://github.com/mewhhaha/scriptw/blob/feat/goose-rewrite/CONTRIBUTING.md#standalone-edge-applications).

# Scriptw, Node and Porffor by workload

All 76 standalone outputs matched. The comparison below keeps losses and inconclusive rows visible. A win requires both upper bounds below 0.98. A loss against a peer requires the corresponding lower bound above 1.02. Each ratio divides Scriptw's median by the peer median. Brackets give a paired 95% bootstrap interval from 3,000 resamples of rotated rounds. These intervals describe within-run noise on a busy machine. They do not account for system drift or multiple testing.

## Reproduce

[Samples and environment](peers.json.xz) include the frozen Scriptw release build fe47adc46, compiler and tool hashes, per-program source and stdout digests, native and Wasm sizes, compilation wall times and Linux peak RSS for the launch and build processes. Node loads source in each launch. Scriptw uses optimized wtime-aot v0.14.0 x64. Porffor alpha 28 (728a70c) uses native output with Clang 23.1.5 and `-j1 -O3`. Node 26.15.0 has its disk compile cache disabled. Use a Linux machine with a C compiler and WABT on PATH.

```sh
taskset -c 3 python3 tests/bench_peers.py --node /path/to/node --porf /path/to/porf --counters --out build/peers.json
python3 tests/report_peers.py build/peers.json
taskset -c 7 python3 tests/bench_embedding.py --workers 1 --batches 48 --repeats 7 --lifecycle build/lifecycle.json
```

The samples used an isolated compiler via `--cli` while the driver checkout advanced. Both runs had identical compiler and Wasm digests. The measured host was a Ryzen 7 7800X3D on Linux, December 16–17, 2026. Use `--gate previous.json` on a controlled host with the same CPU, kernel, peers, backend and workloads. It fails on new unsupported or mismatched Scriptw results and slowdowns with a lower confidence bound above 5%. An identical replay passed. Injecting a delay into the JSON API samples failed the gate.

The six archived fixtures come from f5d970a78. The remaining sources come from the object, JSON and string benchmark generators. The manifest checks fresh edge stdout. Node supplies the other output oracles. Each engine discards two rounds, then takes 15 samples per fresh edge case, seven per other fresh case and nine per warm case. Fresh time covers fork through exit including stdout. Warm cases rotate request order for 50 warmup batches and 5,000 measured batches per process. They consume a response per batch and check the checksum and last serialized result outside the Date.now interval. These handlers exclude HTTP.

Allocation counts, requested bytes, collection counts and final linear memory come from a separate portable Scriptw run with Wasm probes. They include startup, warmup and output. A launcher measures Linux child peak RSS independently of the Python driver. Build costs are single observations. The React and embedded runs below have different boundaries and stay outside the win count.

## Long-lived workers

[React Flight and HTML samples](../2026-12-16/rsc.json.xz) use the DD worker, the same Scriptw compiler digest and Node 26.15.0 on CPU 5. Scriptw took 3.051 ms for Flight and 15.638 ms for HTML versus Node's 0.929 and 5.191 ms. The Porffor host integration is missing. Run the following with the [React fixture](../../../CONTRIBUTING.md) and Node 26.15.0 on PATH.

```sh
taskset -c 5 python3 tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/rsc.json
```

Native Scriptw embedding uses a loaded library. Values are median process CPU µs across seven instances. Initialization ends when the instance is ready. Calls include serialization and the host boundary. Each instance handles one first batch and 48 subsequent batches. All returned strings matched the manifest.

| Worker | Initialization | First batch | Repeated batch |
| --- | ---: | ---: | ---: |
| edge-json-api.js | 921.47 | 288.05 | 144.87 |
| edge-router.js | 868.56 | 136.68 | 101.96 |
| edge-query.js | 1037.66 | 410.47 | 219.98 |
| edge-middleware.js | 878.55 | 104.25 | 76.10 |
| edge-html.js | 906.78 | 270.39 | 254.46 |
| edge-nested-result.js | 1030.30 | 393.58 | 260.57 |

## Fresh processes in ms

40 wins and 30 open comparisons.

| Workload | Scriptw | Node | Porffor | vs Node | vs Porffor | Status |
| --- | ---: | ---: | ---: | --- | --- | --- |
| json-stringify-small | 12.101 | 44.303 | 13.612 | 0.273 [0.263, 0.280] | 0.889 [0.556, 1.014] | Porffor inconclusive |
| objects-callbacks | 33.295 | 68.799 | 25.545 | 0.484 [0.300, 0.554] | 1.303 [0.668, 1.542] | Porffor inconclusive |
| objects-closures | 5.908 | 71.401 | 9.077 | 0.083 [0.052, 0.159] | 0.651 [0.424, 1.319] | Porffor inconclusive |
| objects-computed-key | 10.830 | 42.882 | 6.444 | 0.253 [0.172, 0.404] | 1.681 [1.110, 2.589] | Porffor loss |
| objects-descriptor | 13.203 | 73.200 | 7.673 | 0.180 [0.106, 0.267] | 1.721 [0.554, 2.966] | Porffor inconclusive |
| objects-edge-json-api.js | 36.201 | 138.010 | 51.345 | 0.262 [0.204, 0.637] | 0.705 [0.472, 1.316] | Porffor inconclusive |
| objects-enumerate | 6.591 | 47.996 | 4.658 | 0.137 [0.108, 0.234] | 1.415 [0.817, 2.440] | Porffor inconclusive |
| objects-extend-1 | 11.733 | 60.687 | 8.929 | 0.193 [0.132, 0.227] | 1.314 [1.128, 2.099] | Porffor loss |
| objects-extend-12 | 19.236 | 68.853 | 12.802 | 0.279 [0.279, 0.349] | 1.503 [1.086, 2.519] | Porffor loss |
| objects-extend-16 | 20.484 | 82.971 | 12.406 | 0.247 [0.201, 0.316] | 1.651 [1.226, 2.283] | Porffor loss |
| objects-extend-2 | 12.684 | 73.361 | 8.862 | 0.173 [0.142, 0.220] | 1.431 [0.691, 1.636] | Porffor inconclusive |
| objects-extend-3 | 9.675 | 44.274 | 7.176 | 0.219 [0.132, 0.333] | 1.348 [0.839, 2.020] | Porffor inconclusive |
| objects-extend-4 | 13.708 | 52.447 | 9.245 | 0.261 [0.229, 0.432] | 1.483 [1.236, 2.025] | Porffor loss |
| objects-extend-5 | 16.380 | 89.993 | 9.115 | 0.182 [0.142, 0.255] | 1.797 [1.294, 2.262] | Porffor loss |
| objects-extend-7 | 12.502 | 65.071 | 9.874 | 0.192 [0.126, 0.269] | 1.266 [1.075, 1.421] | Porffor loss |
| objects-extend-8 | 18.139 | 90.113 | 16.592 | 0.201 [0.180, 0.224] | 1.093 [0.856, 1.583] | Porffor inconclusive |
| objects-freeze | 5.323 | 67.970 | 6.640 | 0.078 [0.064, 0.122] | 0.802 [0.545, 2.612] | Porffor inconclusive |
| objects-grow-array | 17.991 | 70.495 | 15.640 | 0.255 [0.155, 0.423] | 1.150 [0.579, 1.472] | Porffor inconclusive |
| objects-invoke-argument | 8.933 | 67.905 | 4.972 | 0.132 [0.119, 0.155] | 1.797 [1.088, 2.083] | Porffor loss |
| objects-named-argument | 3.508 | 66.645 | 4.131 | 0.053 [0.047, 0.092] | 0.849 [0.590, 1.747] | Porffor inconclusive |
| objects-return-argument | 8.897 | 75.900 | 5.738 | 0.117 [0.094, 0.174] | 1.550 [1.006, 2.219] | Porffor inconclusive |
| objects-slice | 14.118 | 55.072 | 6.892 | 0.256 [0.190, 0.492] | 2.049 [1.492, 3.261] | Porffor loss |
| strings-dense | 8.864 | 38.733 | 4.726 | 0.229 [0.147, 0.302] | 1.876 [1.158, 2.444] | Porffor loss |
| strings-early | 9.131 | 40.570 | 6.212 | 0.225 [0.198, 0.363] | 1.470 [1.102, 2.162] | Porffor loss |
| strings-escape | 2.773 | 34.841 | 1.890 | 0.080 [0.062, 0.098] | 1.468 [1.139, 1.674] | Porffor loss |
| strings-ids | 1.117 | 28.559 | 1.289 | 0.039 [0.029, 0.044] | 0.867 [0.412, 1.024] | Porffor inconclusive |
| strings-late | 9.918 | 49.171 | 5.077 | 0.202 [0.150, 0.247] | 1.953 [1.203, 2.374] | Porffor loss |
| strings-plainuri | 1.371 | 28.356 | 0.700 | 0.048 [0.045, 0.062] | 1.959 [1.576, 2.459] | Porffor loss |
| strings-tiny | 4.129 | 48.361 | 4.057 | 0.085 [0.078, 0.104] | 1.018 [0.745, 1.573] | Porffor inconclusive |
| strings-uniuri | 8.634 | 41.603 | 3.764 | 0.208 [0.189, 0.219] | 2.294 [1.968, 2.595] | Porffor loss |
| edge-html | 1.398 | 43.455 | 3.324 | 0.032 [0.018, 0.065] | 0.421 [0.234, 0.859] | win |
| edge-json-api | 1.046 | 38.358 | 2.069 | 0.027 [0.019, 0.037] | 0.506 [0.316, 0.835] | win |
| edge-middleware | 0.612 | 40.587 | 1.638 | 0.015 [0.013, 0.021] | 0.374 [0.327, 0.498] | win |
| edge-nested-result | 1.892 | 48.813 | 3.997 | 0.039 [0.018, 0.063] | 0.473 [0.183, 0.902] | win |
| edge-query | 0.971 | 39.623 | 1.824 | 0.025 [0.021, 0.029] | 0.533 [0.340, 0.655] | win |
| edge-router | 0.605 | 34.541 | 1.402 | 0.018 [0.015, 0.021] | 0.431 [0.354, 0.494] | win |
| json-parse-escaped | 6.003 | 32.677 | 32.238 | 0.184 [0.140, 0.194] | 0.186 [0.128, 0.209] | win |
| json-parse-fractions | 2.642 | 49.152 | 7.613 | 0.054 [0.043, 0.061] | 0.347 [0.201, 0.479] | win |
| json-parse-integers | 15.368 | 67.661 | 54.990 | 0.227 [0.199, 0.279] | 0.279 [0.235, 0.336] | win |
| json-parse-line-items | 9.071 | 49.521 | 24.619 | 0.183 [0.121, 0.224] | 0.368 [0.313, 0.474] | win |
| json-parse-nested | 5.430 | 38.125 | 14.918 | 0.142 [0.120, 0.177] | 0.364 [0.317, 0.462] | win |
| json-parse-prices | 3.578 | 51.621 | 14.611 | 0.069 [0.051, 0.096] | 0.245 [0.227, 0.299] | win |
| json-parse-rows | 11.247 | 52.561 | 28.651 | 0.214 [0.118, 0.279] | 0.393 [0.165, 0.529] | win |
| json-parse-small | 10.345 | 50.259 | 22.853 | 0.206 [0.190, 0.306] | 0.453 [0.327, 0.802] | win |
| json-parse-wide | 6.648 | 33.331 | 9.722 | 0.199 [0.150, 0.229] | 0.684 [0.569, 0.741] | win |
| json-stringify-escaped | 9.150 | 32.746 | 30.062 | 0.279 [0.203, 0.312] | 0.304 [0.245, 0.400] | win |
| json-stringify-fractions | 5.482 | 61.263 | 7.177 | 0.089 [0.063, 0.115] | 0.764 [0.524, 0.897] | win |
| json-stringify-integers | 10.681 | 55.496 | 47.967 | 0.192 [0.142, 0.248] | 0.223 [0.192, 0.259] | win |
| json-stringify-line-items | 11.289 | 61.376 | 16.542 | 0.184 [0.161, 0.203] | 0.682 [0.530, 0.812] | win |
| json-stringify-nested | 3.921 | 29.495 | 15.889 | 0.133 [0.106, 0.221] | 0.247 [0.143, 0.391] | win |
| json-stringify-prices | 5.335 | 42.013 | 8.792 | 0.127 [0.117, 0.154] | 0.607 [0.426, 0.660] | win |
| json-stringify-rows | 8.940 | 32.739 | 19.568 | 0.273 [0.171, 0.320] | 0.457 [0.241, 0.566] | win |
| json-stringify-wide | 3.212 | 42.197 | 12.292 | 0.076 [0.043, 0.108] | 0.261 [0.159, 0.299] | win |
| objects-edge-nested-result.js | 58.576 | 127.532 | 100.736 | 0.459 [0.298, 0.697] | 0.581 [0.391, 0.646] | win |
| objects-find | 12.743 | 67.571 | 35.546 | 0.189 [0.156, 0.270] | 0.358 [0.294, 0.542] | win |
| objects-read-argument | 3.591 | 49.682 | 7.174 | 0.072 [0.051, 0.146] | 0.501 [0.391, 0.935] | win |
| objects-records | 1.621 | 36.845 | 7.155 | 0.044 [0.021, 0.070] | 0.227 [0.124, 0.518] | win |
| objects-serialize-argument | 18.349 | 56.608 | 28.166 | 0.324 [0.236, 0.376] | 0.651 [0.461, 0.731] | win |
| strings-cascade | 13.580 | 111.691 | 210.727 | 0.122 [0.108, 0.136] | 0.064 [0.054, 0.070] | win |
| strings-clean | 5.362 | 90.110 | 31.402 | 0.060 [0.043, 0.067] | 0.171 [0.119, 0.179] | win |
| strings-html | 10.983 | 68.818 | 53.430 | 0.160 [0.136, 0.173] | 0.206 [0.174, 0.218] | win |
| strings-lines | 0.933 | 29.668 | 3.466 | 0.031 [0.027, 0.036] | 0.269 [0.175, 0.327] | win |
| strings-mixed | 0.712 | 25.605 | 1.105 | 0.028 [0.023, 0.044] | 0.644 [0.480, 0.971] | win |
| strings-plain | 8.066 | 43.055 | 10.866 | 0.187 [0.162, 0.228] | 0.742 [0.573, 0.828] | win |
| strings-replHTML | 0.575 | 22.224 | 3.325 | 0.026 [0.024, 0.032] | 0.173 [0.153, 0.215] | win |
| strings-replShort | 0.772 | 30.026 | 7.499 | 0.026 [0.023, 0.037] | 0.103 [0.092, 0.116] | win |
| strings-replText | 0.563 | 21.005 | 1.594 | 0.027 [0.021, 0.035] | 0.353 [0.265, 0.474] | win |
| strings-rows | 1.419 | 22.177 | 2.706 | 0.064 [0.053, 0.064] | 0.524 [0.289, 0.585] | win |
| strings-strings | 0.615 | 27.082 | 0.908 | 0.023 [0.018, 0.026] | 0.678 [0.275, 0.817] | win |
| strings-uni | 2.598 | 29.718 | 3.796 | 0.087 [0.074, 0.096] | 0.684 [0.628, 0.799] | win |

## Warm handlers in µs per batch

1 wins and 5 open comparisons.

| Workload | Scriptw | Node | Porffor | vs Node | vs Porffor | Status |
| --- | ---: | ---: | ---: | --- | --- | --- |
| warm-edge-json-api | 87.000 | 114.400 | 99.800 | 0.760 [0.629, 0.915] | 0.872 [0.738, 1.057] | Porffor inconclusive |
| warm-edge-middleware | 36.200 | 23.000 | 42.000 | 1.574 [1.350, 2.263] | 0.862 [0.724, 1.011] | Node loss, Porffor inconclusive |
| warm-edge-nested-result | 111.200 | 112.800 | 167.800 | 0.986 [0.801, 1.123] | 0.663 [0.575, 0.689] | Node inconclusive |
| warm-edge-query | 203.400 | 209.600 | 165.400 | 0.970 [0.899, 1.097] | 1.230 [1.118, 1.353] | Node inconclusive, Porffor loss |
| warm-edge-router | 63.200 | 31.200 | 47.600 | 2.026 [1.564, 2.309] | 1.328 [1.051, 1.567] | Node loss, Porffor loss |
| warm-edge-html | 174.600 | 646.000 | 525.200 | 0.270 [0.257, 0.285] | 0.332 [0.318, 0.356] | win |

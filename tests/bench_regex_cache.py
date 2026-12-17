"""Measure repeated and changing RegExp sources in paired native processes."""

from bench_strings import benchmark


def programs():
    # Keep observable results for construction, matching and a warm control.
    for name, setup, body in [
        ("literal", "", r's+=/^api\/(\w+)$/i.test("API/tea");'),
        ("constructor", "", 's+=new RegExp("^(tea|cake)$","i").ignoreCase;'),
        ("dynamic-hit", "", 's+=new RegExp("^api/"+(i%8)+"$").test("api/3");'),
        ("working-set-16", "", 's+=new RegExp("^api/"+(i%16)+"$").test("api/3");'),
        ("working-set-17", "", 's+=new RegExp("^api/"+(i%17)+"$").test("api/3");'),
        ("unique", "", 's+=new RegExp("^api/"+i+"$").test("api/3");'),
        ("reuse-object", r"const re=/^api\/(\w+)$/i;", 's+=re.test("API/tea");'),
    ]:
        yield name, setup + "let s=0;for(let i=0;i<50000;i++){" + body + "}print(s);"


if __name__ == "__main__":
    benchmark(programs(), __doc__)

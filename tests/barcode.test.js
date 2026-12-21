const test = require("node:test");
const assert = require("node:assert/strict");
const reader = require("../web/static/js/pages/barcode.js");

// Generate test scanlines from the binary EAN symbol tables.
const L = ["0001101","0011001","0010011","0111101","0100011","0110001","0101111","0111011","0110111","0001011"];
const R = L.map(bits => bits.replace(/[01]/g, bit => bit === "0" ? "1" : "0"));
const G = R.map(bits => bits.split("").reverse().join(""));
function frame(code, parity, reverse = false, vertical = false) {
    const input = code.slice(-2 * parity.length);
    const left = [...parity].map((p,i) => (p === "L" ? L : G)[input[i]]).join("");
    const right = [...input.slice(parity.length)].map(d => R[d]).join("");
    const bars = "00000000000101" + left + "01010" + right + "10100000000000";
    const pixels = Array.from(bars, b => b === "0" ? 231 : 28).flatMap(v => [v,v,v]);
    if (reverse) pixels.reverse();
    const width = vertical ? 32 : pixels.length;
    const height = vertical ? pixels.length : 32;
    const data = new Uint8ClampedArray(width * height * 4);
    for (let i=0; i<width*height; i++) {
        const color = pixels[vertical ? Math.floor(i/width) : i%width];
        data.set([color,color,color,255], i*4);
    }
    return { data, width, height };
}
test("Local scanner handles EAN-13, UPC-A and vertical EAN-8", () => {
    assert.equal(reader.decodeFrame(frame("4006381333931", "LGLLGG")), "4006381333931");
    assert.equal(reader.decodeFrame(frame("842812109140", "LLLLLL", true)), "0842812109140");
    assert.equal(reader.decodeFrame(frame("96385074", "LLLL", true, true)), "96385074");
});
test("Invalid checksums and unrelated numbers are rejected", () => {
    assert.equal(reader.decodeFrame(frame("4006381333932", "LGLLGG")), undefined);
    assert.equal(reader.valid("123"), false);
    assert.equal(reader.valid("842812109140"), true);
});

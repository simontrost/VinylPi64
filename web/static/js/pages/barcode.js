// Local EAN/UPC reader for browsers without BarcodeDetector, including LAN HTTP.
// Four alternating run lengths encode each digit. G parity reverses the widths.
const VinylBarcode = (() => {
    const digits = ["3211","2221","2122","1411","1132","1231","1114","1312","1213","3112"];
    const parity = ["LLLLLL","LLGLGG","LLGGLG","LLGGGL","LGLLGG","LGGLLG","LGGGLL","LGLGLG","LGLGGL","LGGLGL"];

    function valid(code) {
        if (!/^(?:\d{8}|\d{12,13})$/.test(code)) return false;
        return [...code].reverse().reduce((sum, d, i) => sum + Number(d) * (i % 2 ? 3 : 1), 0) % 10 === 0;
    }

    function read(runs, start, half) {
        let pos = start;
        const unit = (runs[start] + runs[start+1] + runs[start+2]) / 3;
        const guard = n => {
            for (let i = 0; i < n; i++) {
                const ratio = runs[pos++] / unit;
                if (!(ratio > .35 && ratio < 1.8)) return false;
            }
            return true;
        };
        if (unit < .9 || !guard(3)) return;
        let left = "", code = "";
        for (let i = 0; i < half * 2; i++) {
            if (i === half && !guard(5)) return;
            const size = (runs[pos]+runs[pos+1]+runs[pos+2]+runs[pos+3]) / 7;
            if (!(size > unit * .55 && size < unit * 1.6)) return;
            let best = .85, digit = -1, kind;
            const allowG = half === 6 && i > 0 && i < half;
            for (let d = 0; d < (allowG ? 20 : 10); d++) {
                let error = 0;
                for (let j = 0; j < 4; j++) {
                    const expected = Number(digits[d % 10][d < 10 ? j : 3-j]);
                    error += (runs[pos+j]/size - expected) ** 2;
                }
                if (error < best) {
                    best = error;
                    digit = d % 10;
                    kind = d < 10 ? "L" : "G";
                }
            }
            if (digit < 0) return;
            pos += 4;
            if (i < half) left += kind;
            code += digit;
        }
        if (!guard(3)) return;
        if (half === 6) code = String(parity.indexOf(left)) + code;
        return valid(code) ? code : undefined;
    }

    function decodeLine(gray) {
        let min = 255, max = 0;
        for (const n of gray) { min = Math.min(min, n); max = Math.max(max, n); }
        if (max - min < 48) return;
        for (const factor of [.5, .37, .63]) {
            const threshold = min + (max-min)*factor;
            const runs = [0];
            let dark = false;
            for (const n of gray) {
                if ((n < threshold) !== dark) { dark = !dark; runs.push(0); }
                runs[runs.length-1]++;
            }
            if (dark) runs.push(0);
            for (let direction = 0; direction < 2; direction++) {
                for (let i = 1; i + 42 < runs.length; i += 2) {
                    if (runs[i-1] < runs[i] * 2) continue;
                    const code = read(runs, i, 6) || read(runs, i, 4);
                    if (code) return code;
                }
                runs.reverse();
            }
        }
    }

    function decodeFrame({ data, width, height }) {
        const votes = new Map();
        for (const vertical of [false, true]) {
            const length = vertical ? height : width;
            const cross = vertical ? width : height;
            const line = new Uint8Array(length);
            for (let i = 0; i < 47; i++) {
                const offset = Math.floor(cross * (.5 + (i % 2 ? -1 : 1) * Math.ceil(i/2)/48));
                for (let x = 0; x < length; x++) {
                    const p = 4 * (vertical ? x * width + offset : offset * width + x);
                    line[x] = (data[p] + 2 * data[p+1] + data[p+2]) >> 2;
                }
                const code = decodeLine(line);
                if (code && votes.has(code)) return code;
                if (code) votes.set(code, true);
            }
        }
    }

    async function detect(source, live) {
        if (typeof BarcodeDetector !== "undefined") {
            try {
                const hits = await new BarcodeDetector().detect(source);
                const hit = hits.find(h => valid(h.rawValue));
                if (hit) return hit.rawValue;
            } catch { /* Continue with the local decoder. */ }
        }
        const w = source.videoWidth || source.naturalWidth || source.width;
        const h = source.videoHeight || source.naturalHeight || source.height;
        if (!w || !h) return;
        const scale = Math.min(1, (live ? 1024 : 1800) / Math.max(w, h));
        const canvas = document.createElement("canvas");
        canvas.width = Math.round(w * scale);
        canvas.height = Math.round(h * scale);
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        ctx.drawImage(source, 0, 0, canvas.width, canvas.height);
        return decodeFrame(ctx.getImageData(0, 0, canvas.width, canvas.height));
    }
    return { valid, detect, decodeFrame };
})();
if (typeof module !== "undefined") module.exports = VinylBarcode;

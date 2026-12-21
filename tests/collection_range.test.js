const test = require("node:test");
const assert = require("node:assert/strict");
const suggestionRange = require("../web/static/js/pages/collection_tools.js");
const eur = value => ({ currency: "EUR", value });

test("Range uses only price suggestions and averages the two middle grades", () => {
    const input = [5, 7.5, 12.5, 47.5, 42.5, 2.5, 22.5, 32.5].map(eur);
    assert.deepEqual(suggestionRange(input), [2.5, 17.5, 47.5].map(eur));
    assert.deepEqual(suggestionRange([eur("19"), eur(7), eur(8)]), [7, 8, 19].map(eur));
});
test("Empty, invalid and mixed-currency ranges stay unavailable", () => {
    assert.equal(suggestionRange({}), null);
    assert.equal(suggestionRange([null, eur(undefined), eur(0)]), null);
    assert.equal(suggestionRange([eur(12), { currency: "USD", value: 15 }]), null);
});

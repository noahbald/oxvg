const { test, describe } = require("node:test");
const assert = require("node:assert");

const { optimise, optimize, convertSvgoConfig, extend, Actor } = require("./index.js");

// Force stable keys for snapshot objects
const snapshotSerialize = (data) =>
  JSON.stringify(
    data,
    (_, value) => {
      if (Array.isArray(value)) {
        return value
          .map((value) => JSON.stringify(value))
          .sort()
          .map((value) => JSON.parse(value));
      }
      return typeof value === "object" &&
        value !== null &&
        !Array.isArray(value)
        ? Object.fromEntries(Object.entries(value))
        : value;
    },
    2,
  );
const snapshotOptions = { serializers: [snapshotSerialize] };

test("optimise basic svg", () => {
  const result = optimise(
    `<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should convert to hex -->
    <g color="black"/>
    <g color="BLACK"/>
    <path fill="rgb(64 64 64)"/>
    <path fill="rgb(64, 64, 64)"/>
    <path fill="rgb(86.27451%,86.666667%,87.058824%)"/>
    <path fill="rgb(-255,100,500)"/>
</svg>`,
  );

  // NOTE: All features are useless, so removed
  assert.equal(result, `<svg xmlns="http://www.w3.org/2000/svg"/>`);
});

describe("pretty formatting", () => {
  // No jobs, so these assertions only exercise serialization.
  const noJobs = extend("None");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg"><g><rect width="10" height="10"/></g></svg>`;

  test("default output is unchanged", () => {
    assert.equal(optimise(svg, noJobs), svg);
    for (const options of [
      undefined,
      null,
      {},
      { pretty: undefined },
      { pretty: false },
      { pretty: "none" },
    ]) {
      assert.equal(optimise(svg, noJobs, options), svg);
    }
  });

  test("pretty true indents nested elements with four spaces", () => {
    assert.equal(
      optimise(svg, noJobs, { pretty: true }),
      `<svg xmlns="http://www.w3.org/2000/svg">\n    <g>\n        <rect width="10" height="10"/>\n    </g>\n</svg>\n`,
    );
  });

  test("pretty number uses the given number of spaces", () => {
    assert.equal(
      optimise(svg, noJobs, { pretty: 2 }),
      `<svg xmlns="http://www.w3.org/2000/svg">\n  <g>\n    <rect width="10" height="10"/>\n  </g>\n</svg>\n`,
    );
  });

  test("pretty tabs uses tab indentation", () => {
    assert.equal(
      optimise(svg, noJobs, { pretty: "tabs" }),
      `<svg xmlns="http://www.w3.org/2000/svg">\n\t<g>\n\t\t<rect width="10" height="10"/>\n\t</g>\n</svg>\n`,
    );
  });

  test("pretty accepts the full CLI indentation range", () => {
    for (const pretty of [0, 255]) {
      const indent = " ".repeat(pretty);
      assert.equal(
        optimise(svg, noJobs, { pretty }),
        `<svg xmlns="http://www.w3.org/2000/svg">\n${indent}<g>\n${indent}${indent}<rect width="10" height="10"/>\n${indent}</g>\n</svg>\n`,
      );
    }
  });

  test("invalid pretty values throw", () => {
    for (const pretty of ["invalid", "2", -1, 256, 1.5, Number.NaN, Number.POSITIVE_INFINITY, {}, []]) {
      assert.throws(
        // @ts-expect-error
        () => optimise(svg, noJobs, { pretty }),
        {
          message:
            "Valid pretty index values are `none`, `tabs`, or a number (integer from 0 to 255), or a boolean",
        },
      );
    }
  });

  test("optimize forwards formatting options", () => {
    assert.equal(
      optimize(svg, noJobs, { pretty: 2 }),
      `<svg xmlns="http://www.w3.org/2000/svg">\n  <g>\n    <rect width="10" height="10"/>\n  </g>\n</svg>\n`,
    );
  });
});

describe("optimise", async () => {
  test("optimise with config", async () => {
    const result = optimise(
      `<svg xmlns="http://www.w3.org/2000/svg">
	    <!-- Should convert to currentColor -->
	    <g color="black"/>
	    <g color="BLACK"/>
	    <g color="none"/>
	    <path fill="rgb(64, 64, 64)"/>
	    <path fill="rgb(86.27451%,86.666667%,87.058824%)"/>
	    <path fill="rgb(-255,100,500)"/>
	    <path fill="none"/>
	</svg>`,
      { convertColors: { method: "CurrentColor" } },
    );

    assert.equal(
      result,
      `<svg xmlns="http://www.w3.org/2000/svg"><!-- Should convert to currentColor --><g color="currentColor"/><g color="currentColor"/><g color="none"/><path fill="currentColor"/><path fill="currentColor"/><path fill="currentColor"/><path fill="none"/></svg>`,
    );
  });

  await test("optimise with invalid config", () => {
    assert.throws(
      () =>
        optimise(
          `<svg xmlns="http://www.w3.org/2000/svg">
	    <!-- Should convert to currentColor -->
	    <g color="black"/>
	    <g color="BLACK"/>
	    <g color="none"/>
	    <path fill="rgb(64, 64, 64)"/>
	    <path fill="rgb(86.27451%,86.666667%,87.058824%)"/>
	    <path fill="rgb(-255,100,500)"/>
	    <path fill="none"/>
	</svg>`,
          // @ts-expect-error
          { unknown: { method: { type: "CurrentColor" } } },
        ),
      { message: "Detected invalid optimise key: unknown" },
    );
  });

  await describe("convertSvgoConfig", () => {
    test("nullish falls back to default", () => {
      const result = convertSvgoConfig();
      assert.deepEqual(result, extend("Default"));
    });

    test("empty", () => {
      const result = convertSvgoConfig([]);
      assert.deepEqual(result, extend("None"));
    });

    test("without parameters", () => {
      const result = convertSvgoConfig([{ name: "inlineStyles" }]);
      /** @type {import("./index.d.ts").Jobs} */
      const expected = {
        inlineStyles: {
          onlyMatchedOnce: true,
          removeMatchedSelectors: true,
          useMqs: ["", "screen"],
          usePseudos: [""],
        },
      };
      assert.deepEqual(result, expected);
    });

    test("with parameters", () => {
      const result = convertSvgoConfig([
        {
          name: "inlineStyles",
          params: {
            onlyMatchedOnce: false,
            // FIXME: Once napi allows optional object values, like `#[serde(default = "...")]`
            removeMatchedSelectors: true,
            useMqs: ["", "screen"],
            usePseudos: [""],
          },
        },
      ]);
      /** @type {import("./index.d.ts").Jobs} */
      const expected = {
        inlineStyles: {
          onlyMatchedOnce: false,
          removeMatchedSelectors: true,
          useMqs: ["", "screen"],
          usePseudos: [""],
        },
      };
      assert.deepEqual(result, expected);
    });

    test("convertPathData", () => {
      const result = convertSvgoConfig([
        {
          name: "convertPathData",
          params: {
            applyTransforms: true,
            applyTransformsStroked: true,
            straightCurves: true,
            convertToQ: true,
            lineShorthands: true,
            convertToZ: true,
            curveSmoothShorthands: true,
            floatPrecision: 2,
            transformPrecision: 2,
            smartArcRounding: true,
            removeUseless: true,
            collapseRepeated: true,
            utilizeAbsolute: true,
            negativeExtraSpace: true,
            forceAbsolutePath: false,
          },
        },
      ]);
      /** @type {import("./index.d.ts").Jobs} */
      const expected = {
        // Should apply when `applyTransforms: true`
        applyTransforms: {
          applyTransformsStroked: true,
          transformPrecision: 2,
        },
        convertPathData: {
          arcCurves: false,
          closeSegments: true,
          joinNodes: true,
          removeCloseLine: false,
          removeEmptySegments: true,
          removeZeroSegments: true,
          smartArcRounding: true,
          straightCurves: true,
          tolerance: {
            angular: 0.001,
            positional: 0.001,
            precision: 2,
          },
          uniteSegments: false,
        },
      };
      assert.deepEqual(result, expected);
    });
  });
});

describe("actor", async () => {
  await test("constructor", ({ assert }) => {
    const actor = new Actor(`<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should convert to hex -->
    <g color="black"/>
    <g color="BLACK"/>
    <path fill="rgb(64 64 64)"/>
    <path fill="rgb(64, 64, 64)"/>
    <path fill="rgb(86.27451%,86.666667%,87.058824%)"/>
    <path fill="rgb(-255,100,500)"/>
</svg>`);
    assert.snapshot(actor.deriveState(), snapshotOptions);
  });

  await test("select", ({ assert }) => {
    const actor = new Actor(`<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should convert to hex -->
    <g class="different-type different-value" color="black"/>
    <g class="different-value" color="blue"/>
    <path class="different-type same-value" fill="rgb(64 64 64)"/>
    <path class="same-value" fill="rgb(64, 64, 64)"/>
    <path fill="rgb(86.27451%,86.666667%,87.058824%)"/>
</svg>`);
    actor.select("path");
    assert.snapshot(actor.deriveState(), snapshotOptions);

    actor.select(".different-value");
    assert.snapshot(actor.deriveState(), snapshotOptions);

    assert.snapshot(actor.document());
  });
});

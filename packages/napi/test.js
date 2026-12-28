const { test, describe } = require("node:test");
const assert = require("node:assert");

const {
  optimise,
  convertSvgoConfig,
  extend,
  Actor,
  Space,
  defaultOptions,
} = require("./index.js");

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

test("extend inherits, disables, and configures preset jobs", () => {
  const defaults = extend("Default");
  assert.deepEqual(extend("Default", null), defaults);
  assert.deepEqual(extend("Default", {}), defaults);

  const expected = { ...defaults, collapseGroups: false };
  delete expected.removeComments;
  delete expected.cleanupIds;

  let reads = 0;
  const result = extend("Default", {
    get removeComments() {
      reads++;
      return undefined;
    },
    cleanupIds: null,
    collapseGroups: false,
  });
  assert.equal(reads, 1);
  assert.deepEqual(result, expected);
  const svg = '<svg xmlns="http://www.w3.org/2000/svg"><!--keep me--></svg>';
  assert.equal(optimise(svg, result), svg);
});

test("extend only disables own enumerable job names", () => {
  const preset = extend("Default");
  const config = Object.create({
    removeComments: undefined,
    removeMetadata: null,
    collapseGroups: false,
  });
  Object.defineProperty(config, "cleanupIds", { value: undefined });
  Object.defineProperty(config, "removeTitle", { value: false });
  config.remove_comments = undefined;
  assert.deepEqual(extend("Default", config), {
    ...preset,
    collapseGroups: false,
    removeTitle: false,
  });
  assert.deepEqual(extend("Default", { remove_comments: undefined }), preset);
  assert.throws(() => extend("Default", { collapseGroups: "invalid" }), /bool/);
});

test("extend reads getters on the original config", () => {
  class Config {
    #collapseGroups = false;
    get collapseGroups() {
      return this.#collapseGroups;
    }
  }
  const config = new Config();
  Object.defineProperty(config, "unknownJob", {
    enumerable: true,
    get() {
      throw new Error("unexpected property read");
    },
  });
  assert.equal(extend("Default", config).collapseGroups, false);
});

test("extend handles overrides for each preset", () => {
  for (const preset of ["Default", "Safe", "None"]) {
    const defaults = extend(preset);
    assert.deepEqual(extend(preset, undefined), defaults);
    const expected = { ...defaults, collapseGroups: false };
    delete expected.removeComments;
    assert.deepEqual(
      extend(preset, { removeComments: undefined, collapseGroups: false }),
      expected,
    );
    assert.deepEqual(
      extend(preset, { removeComments: null, collapseGroups: false }),
      expected,
    );
  }
});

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

  test("optimise with pretty indent spaces", () => {
    const result = optimise(
      `<svg xmlns="http://www.w3.org/2000/svg"><g><rect width="10" height="10"/></g></svg>`,
      extend("None"),
      { ...defaultOptions(), indent: { type: "Spaces", spaces: 4 } },
    );

    assert.equal(
      result,
      `<svg xmlns="http://www.w3.org/2000/svg">\n    <g>\n        <rect width="10" height="10"/>\n    </g>\n</svg>\n`,
    );
  });

  test("optimise with pretty indent tabs and none", () => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg"><g><rect width="10" height="10"/></g></svg>`;
    const tabsResult = optimise(svg, null, {
      ...defaultOptions(),
      indent: { type: "Tabs" },
    });
    assert.equal(
      tabsResult,
      `<svg xmlns="http://www.w3.org/2000/svg">\n\t<path d="M0 0h10v10H0Z"/>\n</svg>\n`,
    );

    const noneResult = optimise(tabsResult, null, {
      ...defaultOptions(),
      indent: { type: "None" },
    });
    assert.equal(
      noneResult,
      `<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0h10v10H0Z"/></svg>`,
    );
  });

  test("optimise with serialize options", () => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg"><g><rect style="color: rgb(255, 0, 0)" width="10" height="10"/><text>  hello  </text></g></svg>`;
    const result = optimise(svg, extend("None"), {
      indent: { type: "Spaces", spaces: 2 },
      attributesIndent: { type: "Spaces", spaces: 2 },
      useSingleQuote: true,
      enableSelfClosing: false,
      trimWhitespace: Space.Never,
      minify: false,
    });

    assert.equal(
      result,
      `<svg\n  xmlns='http://www.w3.org/2000/svg'>\n  <g>\n    <rect\n      style='color: red'\n      width='10'\n      height='10'>\n    </rect>\n    <text>  hello  </text>\n  </g>\n</svg>\n`,
    );

    const minified = optimise(svg, extend("None"), {
      ...defaultOptions(),
      minify: true,
    });
    assert.equal(
      minified,
      `<svg xmlns="http://www.w3.org/2000/svg"><g><rect style="color:red" width="10" height="10"/><text>hello</text></g></svg>`,
    );

    assert.throws(() =>
      optimise(`<svg/>`, null, {
        // @ts-expect-error
        indent: -1,
      }),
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

  await test("document with options", () => {
    const actor = new Actor(
      `<svg xmlns="http://www.w3.org/2000/svg"><g><rect width="10" height="10"/></g></svg>`,
    );
    assert.equal(
      actor.document({
        ...defaultOptions(),
        indent: { type: "Spaces", spaces: 2 },
      }),
      `<svg xmlns="http://www.w3.org/2000/svg">\n  <g>\n    <rect width="10" height="10"/>\n  </g>\n</svg>\n`,
    );
  });
});

const nested = levels => {
  const wrap = (open, middle, close = '') => open.repeat(levels) + middle + close.repeat(levels);
  const chain = entry => Array.from({ length: levels }, (_, index) => entry(index, index + 1)).join('');
  const grow = (value, step) => {
    for (let level = 0; level < levels; level++) value = step(value, level);
    return value;
  };
  const array = () => grow([], inner => [inner]);
  const run = source => (0, eval)(source);
  const sheet = text => new CSSStyleSheet().replaceSync(text);
  const style = (property, value) => {
    document.body.style.setProperty(property, value);
    return getComputedStyle(document.body).getPropertyValue(property);
  };
  const markup = html => {
    document.body.innerHTML = html;
  };
  const elements = (css, tag = () => 'div') => {
    grow(document.body, (parent, level) => {
      const child = parent.appendChild(document.createElement(tag(level)));
      child.style.cssText = css;
      return child;
    }).append('x');
  };
  const drawing = (definitions, shape) =>
    markup(`<svg width="99" height="99"><defs>${chain(definitions)}</defs>${shape}</svg>`);
  const box = '<rect width="99" height="99"';

  return {
    scripts: {
      jsonArray: () => JSON.parse(wrap('[', '', ']')),
      jsonObject: () => JSON.parse(wrap('{"a":', '1', '}')),
      stringify: () => JSON.stringify(array()),
      structuredClone: () => structuredClone(array()),
      postMessage: () => postMessage(array()),
      databaseKey: () => indexedDB.cmp(array(), 1),
      toString: () => String(array()),
      flat: () => array().flat(Infinity),
      parentheses: () => run(wrap('(', '1', ')')),
      arrays: () => run(wrap('[', '', ']')),
      arrows: () => run(wrap('a=>', '1')),
      templates: () => run(wrap('`${', '1', '}`')),
      blocks: () => run(wrap('{', '', '}')),
      negations: () => run(wrap('- ', '1')),
      destructuring: () => run(`let ${wrap('[', 'a', ']')}=[]`),
      classes: () => run(wrap('(class extends ', 'Object', '{})')),
      conditionals: () => run(wrap('1?', '1', ':1')),
      ifs: () => run(wrap('if(1)', ';')),
      powers: () => run(`1${'**1'.repeat(levels)}`),
      constructors: () => run(wrap('new ', 'Object')),
      captures: () => new RegExp(wrap('(', '', ')')),
      alternatives: () => new RegExp(wrap('(?:a|', 'b', ')')).test('b'),
      characterClasses: () => new RegExp(wrap('[', 'a', ']'), 'v'),
      backtracking: () => /^(?:a|b)*$/.test('a'.repeat(levels)),
      prototypes: () => grow({}, Object.create).missing,
      proxies: () => grow({}, target => new Proxy(target, {})).missing,
      iterators: () => grow([1].values(), source => source.map(value => value)).next(),
      generators: () => grow([1], source => (function* () { yield* source; })()).next(),
      ropes: () => grow('a', text => text + 'bcdefgh').indexOf('z'),
      freedArrays: () => void array(),
      freedClosures: () => void grow(null, inner => () => inner),
      freedMaps: () => void grow(null, inner => new Map([[inner, inner]])),
      freedWeakMap: () => {
        const map = new WeakMap();
        grow({}, key => {
          const next = {};
          map.set(key, next);
          return next;
        });
      },
      promises: () => void grow(Promise.resolve(), inner => new Promise(resolve => resolve(inner))),
      getter: () => ({ get self() { return this.self; } }).self,
      toJson: () => JSON.stringify({ toJSON() { return JSON.stringify(this); } }),
      comparator: () => (function sort() { return [2, 1].sort(sort); })(),
      replacer: () => (function replace() { return 'a'.replace(/a/, replace); })(),
      events: () => {
        const repeat = () => dispatchEvent(new Event('repeat'));
        addEventListener('repeat', repeat);
        repeat();
        removeEventListener('repeat', repeat);
      },
      clicks: () => {
        document.body.onclick = () => document.body.click();
        document.body.click();
        document.body.onclick = null;
      },
      xpath: () => document.evaluate(wrap('(', '1', ')'), document),
      urlPattern: () => new URLPattern({ pathname: wrap('{', 'a', '}') }),
      blobs: () => grow(new Blob(['xx']), blob => blob.slice(0)).text(),
    },
    styles: {
      rules: () => sheet('a{&'.repeat(levels)),
      mediaRules: () => sheet('@media all{'.repeat(levels)),
      scopes: () => sheet('@scope (p){'.repeat(levels)),
      containers: () => sheet(`@container ${wrap('(', 'width > 1px', ')')}{}`),
      selectorList: () => sheet('a,'.repeat(levels) + 'a{}'),
      not: () => document.querySelector(wrap(':not(', 'a', ')')),
      is: () => document.querySelector(wrap(':is(', 'a', ')')),
      nthChild: () => document.querySelector(wrap(':nth-child(1 of ', 'a', ')')),
      descendants: () => document.querySelector(wrap('a ', 'a')),
      calc: () => style('width', wrap('calc(', '1px', ')')),
      sums: () => style('width', `calc(1px${' + 1%'.repeat(levels)})`),
      products: () => style('width', `calc(1px${' * (1 + 1% / 1px)'.repeat(levels)})`),
      min: () => style('width', wrap('min(1%, 1px + ', '1px', ')')),
      fallbacks: () => style('width', wrap('var(--missing, ', '1px', ')')),
      environment: () => style('width', wrap('env(missing, ', '1px', ')')),
      conditions: () => style('width', wrap('if(else: ', '1px', ')')),
      unknown: () => style('--unknown', wrap('[{(', '', ')}]')),
      imageSet: () => style('background-image', wrap('image-set(', 'url(x)', ' 1x)')),
      crossFade: () => style('background-image', wrap('cross-fade(', 'url(x)', ', red)')),
      tracks: () => style('grid-template-columns', wrap('repeat(2, ', '1px', ')')),
      sizes: () => markup(`<img sizes="${wrap('calc(', '1px', ')')}" srcset="data:, 1w">`),
      canvasFont: () => {
        document.createElement('canvas').getContext('2d').font = `${wrap('calc(', '1px', ')')} a`;
      },
      keyframes: () => document.body.animate([{ width: wrap('calc(', '1px', ')') }, { width: '9px' }], 1),
    },
    quadratic: {
      colorMix: () => style('color', wrap('color-mix(in srgb, red, ', 'red', ')')),
      relativeColor: () => style('color', wrap('rgb(from ', 'red', ' r g b)')),
      lightDark: () => style('color', wrap('light-dark(red, ', 'red', ')')),
      boundFunctions: () => grow(() => 1, target => target.bind())(),
      variables: () => {
        document.body.style.cssText = chain((index, next) => `--v${index}:var(--v${next});`);
        return style('width', 'var(--v0)');
      },
      layers: () => sheet(`@layer ${wrap('a.', 'a')}{}`),
      media: () => matchMedia(wrap('(', 'width: 1px', ')')).matches,
      negatedMedia: () => matchMedia(wrap('(not ', '(width: 1px)', ')')).matches,
      supports: () => CSS.supports(wrap('(', 'color: red', ')')),
      negatedSupports: () => CSS.supports(wrap('(not ', '(color: red)', ')')),
    },
    markup: {
      blocks: () => markup('<div>'.repeat(levels)),
      formatting: () => markup('<b><p>'.repeat(levels)),
      links: () => markup('<a><table>'.repeat(levels)),
      tables: () => markup('<table><tr><td>'.repeat(levels)),
      templates: () => markup('<template>'.repeat(levels)),
      shadowRoots: () => document.body.setHTMLUnsafe('<div><template shadowrootmode="open">'.repeat(levels)),
      foreignObjects: () => markup('<svg><foreignObject>'.repeat(levels)),
      fractions: () => markup(`<math>${'<mfrac>'.repeat(levels)}`),
      framesets: () => new DOMParser().parseFromString('<frameset>'.repeat(levels), 'text/html'),
      xml: () => new DOMParser().parseFromString(wrap('<a>', '', '</a>'), 'text/xml'),
      entities: () =>
        new DOMParser().parseFromString(
          `<!DOCTYPE a [${chain((index, next) => `<!ENTITY e${index} "&e${next};">`)}]><a>&e0;</a>`,
          'text/xml',
        ),
      contentModel: () =>
        new DOMParser().parseFromString(`<!DOCTYPE a [<!ELEMENT a ${wrap('(', 'b', ')')}>]><a/>`, 'text/xml'),
      customElements: () => {
        customElements.define('x-nested', class extends HTMLElement {
          connectedCallback() {
            this.append(document.createElement('x-nested'));
          }
        });
        document.body.append(document.createElement('x-nested'));
      },
      embeddings: () => markup('\u202b'.repeat(levels) + 'x'),
      isolates: () => markup('\u2067a'.repeat(levels)),
      combiningMarks: () => markup(`a${'\u0301'.repeat(levels)}`),
    },
    boxes: {
      floats: () => elements('float:left;border:1px solid;columns:2'),
      inlines: () => elements('border:1px solid;position:relative', () => 'span'),
      subgrids: () => elements('display:grid;grid-template:subgrid/subgrid'),
      controls: () => elements('', level => (level % 2 ? 'button' : 'fieldset')),
      quotes: () => elements('', () => 'q'),
      effects: () =>
        elements('opacity:.9;transform:rotate(1deg);filter:blur(0);overflow:hidden;border-radius:3px;position:relative'),
      canvasClips: () => {
        const context = document.createElement('canvas').getContext('2d');
        for (let level = 0; level < levels; level++) {
          context.save();
          context.beginPath();
          context.rect(0, 0, 9, 9);
          context.clip();
        }
        context.fillRect(0, 0, 9, 9);
        context.getImageData(0, 0, 1, 1);
      },
    },
    drawings: {
      groups: () => markup(`<svg>${'<g opacity=".9">'.repeat(levels)}${box} />`),
      viewports: () => markup(`${'<svg>'.repeat(levels)}${box} />`),
      spans: () => markup(`<svg><text y="9">${'<tspan>'.repeat(levels)}x`),
      uses: () => drawing((id, next) => `<g id="u${id}"><use href="#u${next}" /></g>`, '<use href="#u0" />'),
      gradients: () =>
        drawing((id, next) => `<linearGradient id="g${id}" href="#g${next}" />`, `${box} fill="url(#g0)" />`),
      patterns: () =>
        drawing(
          (id, next) =>
            `<pattern id="p${id}" width="9" height="9" patternUnits="userSpaceOnUse">${box} fill="url(#p${next})" /></pattern>`,
          `${box} fill="url(#p0)" />`,
        ),
      patternReferences: () =>
        drawing((id, next) => `<pattern id="p${id}" href="#p${next}" />`, `${box} fill="url(#p0)" />`),
      clips: () =>
        drawing(
          (id, next) => `<clipPath id="c${id}" clip-path="url(#c${next})">${box} /></clipPath>`,
          `${box} clip-path="url(#c0)" />`,
        ),
      clippedClips: () =>
        drawing(
          (id, next) => `<clipPath id="c${id}">${box} clip-path="url(#c${next})" /></clipPath>`,
          `${box} clip-path="url(#c0)" />`,
        ),
      masks: () =>
        drawing(
          (id, next) => `<mask id="m${id}" mask="url(#m${next})">${box} fill="white" /></mask>`,
          `${box} mask="url(#m0)" />`,
        ),
      maskedMasks: () =>
        drawing(
          (id, next) => `<mask id="m${id}">${box} fill="white" mask="url(#m${next})" /></mask>`,
          `${box} mask="url(#m0)" />`,
        ),
      markers: () =>
        drawing(
          (id, next) =>
            `<marker id="k${id}"><path d="M0,0L9,9" stroke="red" marker-end="url(#k${next})" /></marker>`,
          '<path d="M0,0L9,9" stroke="red" marker-end="url(#k0)" />',
        ),
      filters: () =>
        drawing(
          (id, next) =>
            `<filter id="f${id}"><feImage href="#r${next}" /></filter><g id="r${id}">${box} filter="url(#f${id})" /></g>`,
          '<use href="#r0" />',
        ),
    },
  };
};

globalThis.nestedInputs = group => Object.keys(nested(0)[group]);

globalThis.feedNestedInput = async (group, name, levels) => {
  document.body.removeAttribute('style');
  document.body.replaceChildren();
  let outcome = 'accepted';
  try {
    await nested(levels)[group][name]();
  } catch {
    outcome = 'rejected';
  }
  void document.body.offsetHeight;
  return outcome;
};

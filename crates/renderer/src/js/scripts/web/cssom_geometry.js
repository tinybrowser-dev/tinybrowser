import { Number, Object, Set, String, Symbol, TypeError } from '../primordials.js';

// https://drafts.csswg.org/cssom-view/#the-geometryutils-interface
// https://drafts.fxtf.org/geometry/#DOMQuad
{
  const __tbDOMRect = globalThis.DOMRect;
  const __tbDOMPoint = globalThis.DOMPoint;
  // https://tc39.es/ecma262/#sec-object.prototype.tostring
  for (const [prototype, tag] of [
    [__tbDOMRect && __tbDOMRect.prototype, 'DOMRect'],
    [__tbDOMPoint && __tbDOMPoint.prototype, 'DOMPoint'],
  ]) {
    if (prototype && prototype[Symbol.toStringTag] === undefined) {
      Object.defineProperty(prototype, Symbol.toStringTag, {
        configurable: true, value: tag,
      });
    }
  }
  // https://webidl.spec.whatwg.org/#es-dictionary
  const __tbDouble = (dictionary, name, fallback) =>
    dictionary[name] === undefined ? fallback : Number(dictionary[name]);
  // https://webidl.spec.whatwg.org/#es-dictionary
  const __tbDictionary = (value, what) => {
    if (value === undefined || value === null) return {};
    if (typeof value !== 'object' && typeof value !== 'function') {
      throw new TypeError(what + ' is not a dictionary');
    }
    return value;
  };
  const __tbPointInit = value => {
    const dictionary = __tbDictionary(value, 'DOMPointInit');
    return new __tbDOMPoint(
      __tbDouble(dictionary, 'x', 0),
      __tbDouble(dictionary, 'y', 0),
      __tbDouble(dictionary, 'z', 0),
      __tbDouble(dictionary, 'w', 1));
  };

  // https://drafts.fxtf.org/geometry/#domquad
  class DOMQuad {
    constructor(p1, p2, p3, p4) {
      const points = [
        __tbPointInit(p1), __tbPointInit(p2),
        __tbPointInit(p3), __tbPointInit(p4),
      ];
      Object.defineProperty(this, '_points', {
        configurable: true, enumerable: false, writable: true, value: points,
      });
    }
    get p1() { return this._points[0]; }
    get p2() { return this._points[1]; }
    get p3() { return this._points[2]; }
    get p4() { return this._points[3]; }
    getBounds() {
      let left = Infinity;
      let top = Infinity;
      let right = -Infinity;
      let bottom = -Infinity;
      for (let index = 0; index < 4; index += 1) {
        const point = this._points[index];
        left = Math.min(left, point.x);
        top = Math.min(top, point.y);
        right = Math.max(right, point.x);
        bottom = Math.max(bottom, point.y);
      }
      return new __tbDOMRect(left, top, right - left, bottom - top);
    }
    toJSON() {
      const point = value => ({
        x: value.x, y: value.y, z: value.z, w: value.w,
      });
      return {
        p1: point(this._points[0]),
        p2: point(this._points[1]),
        p3: point(this._points[2]),
        p4: point(this._points[3]),
      };
    }
    static fromRect(rect) {
      const dictionary = __tbDictionary(rect, 'DOMRectInit');
      const x = __tbDouble(dictionary, 'x', 0);
      const y = __tbDouble(dictionary, 'y', 0);
      const width = __tbDouble(dictionary, 'width', 0);
      const height = __tbDouble(dictionary, 'height', 0);
      return new DOMQuad(
        { x, y },
        { x: x + width, y },
        { x: x + width, y: y + height },
        { x, y: y + height });
    }
    static fromQuad(quad) {
      const dictionary = __tbDictionary(quad, 'DOMQuadInit');
      return new DOMQuad(
        dictionary.p1, dictionary.p2, dictionary.p3, dictionary.p4);
    }
  }
  Object.defineProperty(DOMQuad.prototype, Symbol.toStringTag, {
    configurable: true, value: 'DOMQuad',
  });
  Object.defineProperty(DOMQuad, 'length', { configurable: true, value: 0 });

  // https://drafts.fxtf.org/geometry/#domrectlist
  class DOMRectList {
    constructor(rects) {
      Object.defineProperty(this, '_rects', {
        configurable: true, enumerable: false, writable: true, value: rects,
      });
      for (let index = 0; index < rects.length; index += 1) {
        Object.defineProperty(this, index, {
          configurable: true, enumerable: true, value: rects[index],
        });
      }
    }
    get length() { return this._rects.length; }
    item(index) {
      const position = Number(index) >>> 0;
      return position < this._rects.length ? this._rects[position] : null;
    }
    [Symbol.iterator]() { return this._rects[Symbol.iterator](); }
  }
  Object.defineProperty(DOMRectList.prototype, Symbol.toStringTag, {
    configurable: true, value: 'DOMRectList',
  });
  Object.defineProperty(DOMRectList, 'length', { configurable: true, value: 1 });

  // https://drafts.csswg.org/cssom-view/#dom-element-getboundingclientrect
  // https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
  const __tbRectsOf = list => {
    const rects = [];
    for (let index = 0; index < list.length; index += 1) {
      const rect = list[index];
      rects.push(rect instanceof __tbDOMRect
        ? rect
        : new __tbDOMRect(rect.x, rect.y, rect.width, rect.height));
    }
    return rects;
  };
  const __tbWrapRectMethod = (prototype, name, list) => {
    const native = prototype[name];
    if (typeof native !== 'function') return;
    const wrapped = list
      ? function (...args) { return new DOMRectList(__tbRectsOf(native.apply(this, args))); }
      : function (...args) {
        const rect = native.apply(this, args);
        return new __tbDOMRect(rect.x, rect.y, rect.width, rect.height);
      };
    Object.defineProperty(wrapped, 'length', {
      configurable: true, value: native.length,
    });
    Object.defineProperty(prototype, name, {
      configurable: true, enumerable: true, writable: true, value: wrapped,
    });
  };
  if (globalThis.Element) {
    __tbWrapRectMethod(Element.prototype, 'getBoundingClientRect', false);
    __tbWrapRectMethod(Element.prototype, 'getClientRects', true);
  }
  if (globalThis.Range) {
    // https://drafts.csswg.org/cssom-view/#extensions-to-the-range-interface
    if (typeof Range.prototype.getClientRects !== 'function') {
      const __tbRangeRects = range => {
        const start = range.startContainer;
        const end = range.endContainer;
        if (!start || !start.isConnected) return [];
        const rects = [];
        const pushElementRects = element => {
          if (!element || element.nodeType !== 1) return;
          for (const rect of __tbRectsOf(element.getClientRects())) {
            rects.push(rect);
          }
        };
        if (range.collapsed) {
          const target = start.nodeType === 1 ? start : start.parentElement;
          pushElementRects(target);
          return rects;
        }
        const ancestor = range.commonAncestorContainer;
        if (ancestor.nodeType === 3) {
          pushElementRects(ancestor.parentElement);
          return rects;
        }
        const selectedElements = new Set();
        const walker = (ancestor.ownerDocument || ancestor).createTreeWalker(ancestor, 5);
        let current = walker.currentNode;
        while (current !== null) {
          if (range.intersectsNode(current)) {
            if (current.nodeType === 1) {
              if (!selectedElements.has(current.parentElement)) {
                const startCmp = range.comparePoint(current, 0);
                const endCmp = range.comparePoint(current, current.childNodes.length);
                if (startCmp === 0 && endCmp === 0) {
                  selectedElements.add(current);
                  pushElementRects(current);
                }
              }
            } else if (current.nodeType === 3) {
              const parent = current.parentElement;
              if (parent && !selectedElements.has(parent)) {
                selectedElements.add(parent);
                pushElementRects(parent);
              }
            }
          }
          current = walker.nextNode();
        }
        if (rects.length === 0) {
          pushElementRects(start.nodeType === 1 ? start : start.parentElement);
          if (end !== start) {
            pushElementRects(end.nodeType === 1 ? end : end.parentElement);
          }
        }
        return rects;
      };
      Object.defineProperty(Range.prototype, 'getClientRects', {
        value: function getClientRects() {
          return new DOMRectList(__tbRangeRects(this));
        },
        configurable: true, enumerable: true, writable: true,
      });
      Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
        value: function getBoundingClientRect() {
          const rects = __tbRangeRects(this);
          if (rects.length === 0) return new __tbDOMRect(0, 0, 0, 0);
          let left = Infinity;
          let top = Infinity;
          let right = -Infinity;
          let bottom = -Infinity;
          for (const rect of rects) {
            if (rect.left < left) left = rect.left;
            if (rect.top < top) top = rect.top;
            if (rect.right > right) right = rect.right;
            if (rect.bottom > bottom) bottom = rect.bottom;
          }
          return new __tbDOMRect(left, top, right - left, bottom - top);
        },
        configurable: true, enumerable: true, writable: true,
      });
    } else {
      __tbWrapRectMethod(Range.prototype, 'getBoundingClientRect', false);
      __tbWrapRectMethod(Range.prototype, 'getClientRects', true);
    }
  }

  const __tbPixels = value => {
    const number = Number.parseFloat(value);
    return Number.isFinite(number) ? number : 0;
  };
  const __tbEdges = node => {
    const style = getComputedStyle(node);
    return {
      marginTop: __tbPixels(style.marginTop),
      marginRight: __tbPixels(style.marginRight),
      marginBottom: __tbPixels(style.marginBottom),
      marginLeft: __tbPixels(style.marginLeft),
      borderTop: __tbPixels(style.borderTopWidth),
      borderRight: __tbPixels(style.borderRightWidth),
      borderBottom: __tbPixels(style.borderBottomWidth),
      borderLeft: __tbPixels(style.borderLeftWidth),
      paddingTop: __tbPixels(style.paddingTop),
      paddingRight: __tbPixels(style.paddingRight),
      paddingBottom: __tbPixels(style.paddingBottom),
      paddingLeft: __tbPixels(style.paddingLeft),
    };
  };
  const __tbBoxType = (value, what) => {
    const box = value === undefined ? 'border' : String(value);
    if (box !== 'margin' && box !== 'border' && box !== 'padding' && box !== 'content') {
      throw new TypeError(what + ' is not a box type');
    }
    return box;
  };
  // https://drafts.csswg.org/cssom-view/#the-geometryutils-interface
  const __tbBoxOffset = (node, box) => {
    if (!node || node.nodeType !== 1 || box === 'border') return { x: 0, y: 0 };
    const edges = __tbEdges(node);
    if (box === 'margin') return { x: -edges.marginLeft, y: -edges.marginTop };
    if (box === 'padding') return { x: edges.borderLeft, y: edges.borderTop };
    return {
      x: edges.borderLeft + edges.paddingLeft,
      y: edges.borderTop + edges.paddingTop,
    };
  };
  const __tbDocumentOf = node => {
    if (!node) throw new TypeError('not a GeometryNode');
    return node.nodeType === 9 ? node : node.ownerDocument;
  };
  const __tbDisplayed = node => {
    if (!node) return false;
    if (node.nodeType === 9) return true;
    if (node.nodeType === 1) return getComputedStyle(node).display !== 'none';
    if (node.nodeType === 3) {
      return node.parentElement ? __tbDisplayed(node.parentElement) : false;
    }
    return false;
  };
  // https://drafts.csswg.org/cssom-view/#the-geometryutils-interface
  const __tbRectsFor = node => {
    if (node.nodeType === 9) {
      const root = node.documentElement;
      const width = root ? root.clientWidth : node.defaultView.innerWidth;
      const height = root ? root.clientHeight : node.defaultView.innerHeight;
      return [new __tbDOMRect(0, 0, width, height)];
    }
    if (!__tbDisplayed(node)) return [];
    if (node.nodeType === 3) {
      if (typeof Range.prototype.getClientRects !== 'function') {
        return node.parentElement ? __tbRectsFor(node.parentElement) : [];
      }
      const range = node.ownerDocument.createRange();
      range.selectNodeContents(node);
      return __tbRectsOf(range.getClientRects());
    }
    return __tbRectsOf(node.getClientRects());
  };
  // https://drafts.csswg.org/cssom-view/#check-the-documents-for-coordinate-conversion
  const __tbViewportOffset = document => {
    const view = document.defaultView;
    if (!view || view.top === view) return { x: 0, y: 0 };
    const frame = view.frameElement;
    if (!frame) {
      throw new DOMException('The documents are not same origin', 'SecurityError');
    }
    const [quad] = host.__tbBoxQuads(frame, 'content');
    const parent = __tbViewportOffset(frame.ownerDocument);
    if (quad === undefined) return parent;
    return { x: parent.x + quad[0], y: parent.y + quad[1] };
  };
  const __tbMatrixOf = node => {
    const offset = __tbViewportOffset(__tbDocumentOf(node));
    if (node.nodeType === 9) return [1, 0, 0, 1, offset.x, offset.y];
    if (node.nodeType === 1) {
      const matrix = __tbDisplayed(node) ? host.__tbClientMatrix(node) : null;
      if (matrix === null) return null;
      const [a, b, c, d, e, f] = matrix;
      return [a, b, c, d, e + offset.x, f + offset.y];
    }
    const rects = __tbRectsFor(node);
    if (rects.length === 0) return null;
    return [1, 0, 0, 1, offset.x + rects[0].left, offset.y + rects[0].top];
  };
  const __tbMap = ([a, b, c, d, e, f], x, y) => ({ x: a * x + c * y + e, y: b * x + d * y + f });
  const __tbInvert = ([a, b, c, d, e, f]) => {
    const determinant = a * d - b * c;
    return [
      d / determinant, -b / determinant, -c / determinant, a / determinant,
      (c * f - d * e) / determinant, (b * e - a * f) / determinant,
    ];
  };

  // https://drafts.csswg.org/cssom-view/#dom-geometryutils-convertpointfromnode
  const __tbMatrices = (target, from) => {
    const thisDocument = __tbDocumentOf(target);
    const fromDocument = __tbDocumentOf(from);
    if (thisDocument !== fromDocument) {
      const thisOrigin = thisDocument.location && thisDocument.location.origin;
      const fromOrigin = fromDocument.location && fromDocument.location.origin;
      if (thisOrigin === undefined || fromOrigin === undefined || thisOrigin !== fromOrigin) {
        throw new DOMException('The documents are not same origin', 'SecurityError');
      }
    }
    const thisMatrix = __tbMatrixOf(target);
    const fromMatrix = __tbMatrixOf(from);
    if (thisMatrix === null || fromMatrix === null) {
      throw new DOMException('The node generates no box', 'NotFoundError');
    }
    return { toThis: __tbInvert(thisMatrix), fromMatrix };
  };
  const __tbPointIn = (matrices, point, target, from, fromBox, toBox) => {
    const fromOffset = __tbBoxOffset(from, fromBox);
    const toOffset = __tbBoxOffset(target, toBox);
    const client = __tbMap(matrices.fromMatrix, point.x + fromOffset.x, point.y + fromOffset.y);
    const local = __tbMap(matrices.toThis, client.x, client.y);
    return new __tbDOMPoint(local.x - toOffset.x, local.y - toOffset.y);
  };
  const __tbOptions = (options, what) => __tbDictionary(options, what);
  // https://drafts.csswg.org/cssom-view/#dom-geometryutils-convertquadfromnode
  const __tbConvertQuad = (target, quad, from, options) => {
    const dictionary = __tbOptions(options, 'ConvertCoordinateOptions');
    const fromBox = __tbBoxType(dictionary.fromBox, 'fromBox');
    const toBox = __tbBoxType(dictionary.toBox, 'toBox');
    const matrices = __tbMatrices(target, from);
    const source = DOMQuad.fromQuad(quad);
    return new DOMQuad(
      __tbPointIn(matrices, source.p1, target, from, fromBox, toBox),
      __tbPointIn(matrices, source.p2, target, from, fromBox, toBox),
      __tbPointIn(matrices, source.p3, target, from, fromBox, toBox),
      __tbPointIn(matrices, source.p4, target, from, fromBox, toBox));
  };

  // https://drafts.csswg.org/cssom-view/#dom-geometryutils-getboxquads
  const __tbGetBoxQuads = (node, options) => {
    const dictionary = __tbOptions(options, 'BoxQuadOptions');
    const document = __tbDocumentOf(node);
    const relativeTo = dictionary.relativeTo === undefined ? document : dictionary.relativeTo;
    const box = __tbBoxType(dictionary.box, 'box');
    const offset = __tbViewportOffset(document);
    const corners = node.nodeType === 1
      ? host.__tbBoxQuads(node, box)
      : __tbRectsFor(node).map(rect => [
        rect.left, rect.top, rect.right, rect.top, rect.right, rect.bottom, rect.left, rect.bottom,
      ]);
    if (corners.length === 0 || !__tbDisplayed(node)) return [];
    const { toThis } = __tbMatrices(relativeTo, node);
    return corners.map(quad => new DOMQuad(...[0, 2, 4, 6].map(
      index => __tbMap(toThis, quad[index] + offset.x, quad[index + 1] + offset.y))));
  };

  // https://drafts.csswg.org/cssom-view/#dom-geometryutils-convertquadfromnode
  const __tbInstallGeometry = prototype => {
    if (!prototype) return;
    Object.defineProperty(prototype, 'getBoxQuads', {
      configurable: true, enumerable: true, writable: true,
      value: function getBoxQuads(options) { return __tbGetBoxQuads(this, options); },
    });
    Object.defineProperty(prototype, 'convertQuadFromNode', {
      configurable: true, enumerable: true, writable: true,
      value: function convertQuadFromNode(quad, from, options) {
        return __tbConvertQuad(this, quad, from, options);
      },
    });
    Object.defineProperty(prototype, 'convertRectFromNode', {
      configurable: true, enumerable: true, writable: true,
      value: function convertRectFromNode(rect, from, options) {
        return __tbConvertQuad(this, DOMQuad.fromRect(rect), from, options);
      },
    });
    Object.defineProperty(prototype, 'convertPointFromNode', {
      configurable: true, enumerable: true, writable: true,
      value: function convertPointFromNode(point, from, options) {
        const dictionary = __tbOptions(options, 'ConvertCoordinateOptions');
        const fromBox = __tbBoxType(dictionary.fromBox, 'fromBox');
        const toBox = __tbBoxType(dictionary.toBox, 'toBox');
        return __tbPointIn(
          __tbMatrices(this, from), __tbPointInit(point), this, from, fromBox, toBox);
      },
    });
  };
  __tbInstallGeometry(globalThis.Element && Element.prototype);
  __tbInstallGeometry(globalThis.Text && Text.prototype);
  __tbInstallGeometry(globalThis.Document && Document.prototype);

  for (const [name, value] of [['DOMQuad', DOMQuad], ['DOMRectList', DOMRectList]]) {
    Object.defineProperty(globalThis, name, {
      configurable: true, enumerable: false, writable: true, value,
    });
  }
}

// What src/page.rs loads before any design: the page, React, and React as modules to import.
import './polyfills.js';
import './intl.js';
import { page } from './page.js';
import * as React from 'react';
import * as ReactDOM from 'react-dom';
import * as client from 'react-dom/client';
import * as jsx from 'react/jsx-runtime';

const modules = {
  react: React,
  'react-dom': ReactDOM,
  'react-dom/client': client,
  'react/jsx-runtime': jsx,
};
globalThis.__look = {
  ...page,
  modules,
  /** Source of an ES module that hands out one of the modules above. */
  source(name) {
    const names = Object.keys(modules[name]).filter(
      (k) => k !== 'default' && /^[A-Za-z_$][\w$]*$/.test(k),
    );
    return `const m = __look.modules[${JSON.stringify(name)}];\nexport default m.default ?? m;\nexport const { ${names.join(', ')} } = m;\n`;
  },
  mount(Component, props) {
    if (typeof Component !== 'function' && typeof Component !== 'object') {
      page.report('The artboard has no default export to draw.');
      return;
    }
    const root = client.createRoot(page.root, {
      onUncaughtError: page.report,
      onCaughtError: page.report,
    });
    ReactDOM.flushSync(() => root.render(React.createElement(Component, props)));
  },
};

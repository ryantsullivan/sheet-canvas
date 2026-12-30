/** Source of an ES module that hands out one of the modules that are built in. */
export function source(modules, name) {
  const names = Object.keys(modules[name]).filter(
    (key) => key !== 'default' && /^[A-Za-z_$][\w$]*$/.test(key),
  );
  return (
    `const m = __motion.modules[${JSON.stringify(name)}];\n` +
    `export default m.default ?? m;\nexport const { ${names.join(', ')} } = m;\n`
  );
}

// Real TypeScript written by others: DOMPurify, which Monaco depends on.
const fs = require('node:fs');
const path = require('node:path');

module.exports = () => {
  // More sources on the machine, listed by a file of cases.
  if (process.env.MORE_CASES) return require(process.env.MORE_CASES)();
  const dir = path.resolve(__dirname, '../../node_modules/dompurify/src');
  if (!fs.existsSync(dir)) return [];
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.ts')).sort()
    .map((f) => [`file:///${f}`, fs.readFileSync(path.join(dir, f), 'utf8')]);
  return [
    { name: 'real-dompurify', options: { strict: true }, files },
    { name: 'real-dompurify-loose', options: {}, files },
  ];
};

/**
 * The file extensions `lidc` treats as code: those `comment_syntax_for` in
 * `crates/lid-core/src/parse/source.rs` knows a comment syntax for, in that
 * table's order. `code-extensions.test.ts` fails when the two drift apart.
 */
export const CODE_EXTENSIONS: readonly string[] = [
    'rs', 'go', 'java', 'scala', 'sc', 'sbt', 'kt', 'kts', 'swift', 'cs', 'cpp', 'c', 'h', 'hpp',
    'ts', 'tsx', 'js', 'jsx', 'mjs', 'cjs', 'mts', 'cts', 'proto', 'dart', 'groovy', 'gradle',
    'py', 'rb', 'sh', 'bash', 'zsh', 'fish', 'ps1', 'ex', 'exs',
    'zig', 'php', 'tf', 'hcl', 'sql', 'lua', 'hs',
    'clj', 'cljs', 'cljc',
];

/** A glob matching any file with one of `CODE_EXTENSIONS`, whatever its language ID. */
export const CODE_PATTERN = `**/*.{${CODE_EXTENSIONS.join(',')}}`;

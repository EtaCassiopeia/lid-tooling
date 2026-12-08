// Suites share one workspace and some edit it, so their order is fixed
// here rather than left to file-glob order. Editing suites come last.
import './00-navigator-open.suite';
import './01-activation.suite';
import './01-status.suite';
import './02-diagnostics.suite';
import './03-navigation.suite';
import './04-highlighting.suite';
import './04-codelens.suite';
import './04-semantic-tokens.suite';
import './04-index-navigation.suite';
import './05-rename.suite';
import './06-quick-fixes.suite';

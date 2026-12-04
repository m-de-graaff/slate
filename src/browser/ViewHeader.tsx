import Icon from "../Icon";

type Props = {
  /** The section shown in place of the page. */
  title: string;
  /** The title of the tab underneath, which back returns to. */
  tabTitle: string;
  onBack: () => void;
};

/**
 * Over a section of the app (library, history, downloads, settings) instead of the address
 * bar: it says where you are, and leads back to the page you came from. Same height as the
 * toolbar, so the page area underneath does not move.
 */
export default function ViewHeader({ title, tabTitle, onBack }: Props) {
  const back = tabTitle.trim() || "New tab";
  return (
    <header className="view-header">
      <button type="button" className="ghost small crumb" aria-label={`Back to ${back}`} onClick={onBack}>
        <Icon name="back" size={14} />
        <span className="crumb-tab">{back}</span>
      </button>
      <span className="crumb-sep" aria-hidden="true">
        /
      </span>
      <span className="crumb-current">{title}</span>
      <span className="view-header-hint" aria-hidden="true">
        <kbd>Esc</kbd> to go back
      </span>
    </header>
  );
}

import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Check, ChevronDown, Search } from "lucide-react";

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  icon?: ReactNode;
  keywords?: string;
}

export function Select<T extends string = string>({
  id,
  label,
  ariaLabel,
  value,
  options,
  onChange,
  disabled = false,
  searchable = false,
  searchPlaceholder = "Search…",
  emptyText = "No matches",
}: {
  id?: string;
  label?: string;
  ariaLabel?: string;
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
  searchable?: boolean;
  searchPlaceholder?: string;
  emptyText?: string;
}) {
  const generatedId = useId();
  const triggerId = id ?? generatedId;
  const listboxId = `${triggerId}-listbox`;
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  const selected = options.find(opt => opt.value === value) ?? options[0];
  const term = query.trim().toLowerCase();
  const filtered = searchable && term
    ? options.filter(opt => (
      opt.label.toLowerCase().includes(term)
      || opt.value.toLowerCase().includes(term)
      || (opt.keywords?.toLowerCase().includes(term) ?? false)
    ))
    : options;

  const clampedActive = filtered.length
    ? Math.min(Math.max(0, activeIndex), filtered.length - 1)
    : -1;

  function openMenu() {
    if (disabled) return;
    setQuery("");
    const currentIndex = options.findIndex(opt => opt.value === value);
    setActiveIndex(currentIndex >= 0 ? currentIndex : 0);
    setOpen(true);
  }

  function closeMenu(restoreFocus = false) {
    setOpen(false);
    setQuery("");
    if (restoreFocus) triggerRef.current?.focus();
  }

  function choose(next: T) {
    onChange(next);
    closeMenu(true);
  }

  useLayoutEffect(() => {
    if (!open) return;
    function position() {
      const trigger = triggerRef.current;
      const popover = popoverRef.current;
      if (!trigger || !popover) return;
      const rect = trigger.getBoundingClientRect();
      const width = Math.min(Math.max(rect.width, 180), window.innerWidth - 16);
      const left = Math.min(Math.max(8, rect.left), window.innerWidth - width - 8);
      const spaceBelow = window.innerHeight - rect.bottom - 8;
      const spaceAbove = rect.top - 8;
      const flip = spaceBelow < 180 && spaceAbove > spaceBelow;
      const maxHeight = Math.max(120, Math.min(280, flip ? spaceAbove - 4 : spaceBelow - 4));
      popover.style.width = `${width}px`;
      popover.style.left = `${left}px`;
      popover.style.maxHeight = `${maxHeight}px`;
      if (flip) {
        popover.style.top = "auto";
        popover.style.bottom = `${window.innerHeight - rect.top + 4}px`;
      } else {
        popover.style.bottom = "auto";
        popover.style.top = `${rect.bottom + 4}px`;
      }
    }
    position();
    window.addEventListener("resize", position);
    document.addEventListener("scroll", position, true);
    return () => {
      window.removeEventListener("resize", position);
      document.removeEventListener("scroll", position, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    if (searchable) searchRef.current?.focus({ preventScroll: true });
    function handleOutside(event: PointerEvent) {
      if (!rootRef.current?.contains(event.target as Node)) {
        setOpen(false);
        setQuery("");
      }
    }
    document.addEventListener("pointerdown", handleOutside, true);
    return () => document.removeEventListener("pointerdown", handleOutside, true);
  }, [open, searchable]);

  function handleKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!open) {
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)) {
        event.preventDefault();
        openMenu();
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeMenu(true);
    } else if (event.key === "Tab") {
      closeMenu(false);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      if (filtered.length) setActiveIndex((clampedActive + 1) % filtered.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      if (filtered.length) setActiveIndex((clampedActive - 1 + filtered.length) % filtered.length);
    } else if (event.key === "Home") {
      event.preventDefault();
      if (filtered.length) setActiveIndex(0);
    } else if (event.key === "End") {
      event.preventDefault();
      if (filtered.length) setActiveIndex(filtered.length - 1);
    } else if (event.key === "Enter") {
      if (clampedActive >= 0 && filtered[clampedActive]) {
        event.preventDefault();
        choose(filtered[clampedActive].value);
      }
    }
  }

  const control = (
    <div ref={rootRef} className="select-root" onKeyDown={handleKeyDown}>
      <button
        ref={triggerRef}
        id={triggerId}
        type="button"
        role="combobox"
        className="select-trigger"
        disabled={disabled}
        data-value={value}
        aria-label={!label ? ariaLabel : undefined}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={open ? listboxId : undefined}
        onClick={() => (open ? closeMenu(false) : openMenu())}
      >
        {selected?.icon && <span className="select-icon" aria-hidden="true">{selected.icon}</span>}
        <span className="select-value">{selected?.label ?? ""}</span>
        <ChevronDown size={15} aria-hidden="true" className={"select-chevron" + (open ? " open" : "")} />
      </button>
      {open && (
        <div ref={popoverRef} className="select-popover">
          {searchable && (
            <div className="select-search">
              <Search size={14} aria-hidden="true" />
              <input
                ref={searchRef}
                type="text"
                value={query}
                placeholder={searchPlaceholder}
                aria-label={searchPlaceholder}
                spellCheck={false}
                onChange={event => {
                  setQuery(event.target.value);
                  setActiveIndex(0);
                }}
              />
            </div>
          )}
          <div role="listbox" id={listboxId} className="select-listbox">
            {filtered.length ? filtered.map((opt, index) => (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={opt.value === value}
                className={"select-option" + (index === clampedActive ? " active" : "")}
                onMouseEnter={() => setActiveIndex(index)}
                onClick={() => choose(opt.value)}
              >
                {opt.icon && <span className="select-icon" aria-hidden="true">{opt.icon}</span>}
                <span className="select-option-label">{opt.label}</span>
                {opt.value === value && <Check size={14} className="select-check" aria-hidden="true" />}
              </button>
            )) : <p className="select-empty">{emptyText}</p>}
          </div>
        </div>
      )}
    </div>
  );

  if (!label) return control;
  return (
    <div className="field-group">
      <label htmlFor={triggerId}>{label}</label>
      {control}
    </div>
  );
}

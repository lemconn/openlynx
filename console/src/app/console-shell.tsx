import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BarChart3, Cable, FileText, Grid2X2, House, KeyRound, LogOut, Menu, Moon, PanelLeftClose, PanelLeftOpen, Plug, Settings2, Sun,
} from "lucide-react";
import { Link, NavLink, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { resolveInitialLocale, type Locale } from "@/shared/i18n";
import { getVersion, listResources, signOut, type Session } from "@/shared/api";
import { OpenLynxWordmark } from "@/ui/brand-logo";
import { CommandPalette } from "./command-palette";
import { Connect } from "@/modules/connect/connect-page";
import { copy, type Copy } from "@/shared/i18n";
import { KeysPage } from "@/modules/keys/keys-page";
import { McpsPage } from "@/modules/mcps/mcps-page";
import { ModelsPage } from "@/modules/models/models-page";
import { Overview } from "@/modules/overview/overview-page";
import { ProvidersPage } from "@/modules/providers/providers-page";
import { Logs } from "@/modules/logs/logs-page";
import { SessionGate } from "./session-gate";
import { Settings } from "@/modules/settings/settings-page";
import { UsagePage } from "@/modules/usage/usage-page";
import { useTheme, type ThemeMode } from "@/shared/theme";
import { ToastProvider } from "@/ui/toast";
import "@/styles/index.css";

function initialLocale(): Locale {
  try { return resolveInitialLocale(localStorage.getItem("openlynx.locale")); }
  catch { return "en-US"; }
}

function initialSidebarCollapsed(): boolean {
  try { return localStorage.getItem("openlynx.sidebar.collapsed") === "1"; }
  catch { return false; }
}

export function Console() {
  const [locale, setLocale] = useState(initialLocale);
  const theme = useTheme();
  const c = copy[locale];
  useEffect(() => {
    document.documentElement.lang = locale;
    try { localStorage.setItem("openlynx.locale", locale); } catch { /* Private windows can disable storage. */ }
  }, [locale]);
  const language = (
    <div role="group" aria-label={c.locale} className="language">
      {(["en-US", "zh-CN"] as const).map(value => (
        <button key={value} lang={value} aria-pressed={locale === value} onClick={() => setLocale(value)}>
          {value === "en-US" ? "EN" : "中文"}
        </button>
      ))}
    </div>
  );
  return (
    <ToastProvider>
      <SessionGate c={c} language={language}>
        {(session, endSession) => (
          <Workspace
            c={c}
            locale={locale}
            language={language}
            session={session}
            endSession={endSession}
            themeMode={theme.mode}
            resolvedTheme={theme.resolved}
            setThemeMode={theme.setMode}
            toggleTheme={theme.toggle}
          />
        )}
      </SessionGate>
    </ToastProvider>
  );
}

function Workspace({
  c,
  locale,
  language,
  session,
  endSession,
  themeMode,
  resolvedTheme,
  setThemeMode,
  toggleTheme,
}: {
  c: Copy;
  locale: Locale;
  language: ReactNode;
  session: Session;
  endSession: (passwordSet: boolean) => void;
  themeMode: ThemeMode;
  resolvedTheme: "dark" | "light";
  setThemeMode: (mode: ThemeMode) => void;
  toggleTheme: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [railCollapsed, setRailCollapsed] = useState(initialSidebarCollapsed);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [logoutState, setLogoutState] = useState<"idle" | "busy" | "failed">("idle");
  const menuButton = useRef<HTMLButtonElement>(null);
  const sidebar = useRef<HTMLElement>(null);
  const gPending = useRef(false);
  const navigate = useNavigate();
  const location = useLocation();
  const modelsQuery = useQuery({
    queryKey: ["console", "list", "models"],
    queryFn: ({ signal }) => listResources("models", signal),
  });
  const mcpsQuery = useQuery({
    queryKey: ["console", "list", "mcps"],
    queryFn: ({ signal }) => listResources("mcps", signal),
  });
  const keysQuery = useQuery({
    queryKey: ["console", "list", "keys"],
    queryFn: ({ signal }) => listResources("keys", signal),
  });
  const version = useQuery({
    queryKey: ["console", "version"],
    queryFn: ({ signal }) => getVersion(signal),
    staleTime: Infinity,
  });

  const titles: Record<string, string> = {
    "/connect": c.connectNav,
    "/models": c.models,
    "/models/providers": c.providers,
    "/mcps": "MCP",
    "/keys": c.keys,
    "/usage": c.usageNav,
    "/logs": c.logs,
    "/settings": c.settings,
  };
  const title = titles[location.pathname] ?? c.overview;
  useEffect(() => { document.title = title + " · OpenLynx"; }, [title]);

  async function logout() {
    if (logoutState === "busy") return;
    setLogoutState("busy");
    try {
      await signOut();
      endSession(true);
    } catch {
      setLogoutState("failed");
    }
  }

  useEffect(() => {
    try { localStorage.setItem("openlynx.sidebar.collapsed", railCollapsed ? "1" : "0"); }
    catch { /* Private windows can disable storage. */ }
  }, [railCollapsed]);

  useEffect(() => {
    if (!menuOpen) return;
    sidebar.current?.querySelector<HTMLAnchorElement>('nav [aria-current="page"]')?.focus();
    const desktop = window.matchMedia("(min-width: 901px)");
    const closeOnDesktop = () => { if (desktop.matches) setMenuOpen(false); };
    desktop.addEventListener("change", closeOnDesktop);
    const opener = menuButton.current;
    return () => {
      desktop.removeEventListener("change", closeOnDesktop);
      if (!desktop.matches) opener?.focus();
    };
  }, [menuOpen]);

  useEffect(() => {
    function shortcuts(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k" && !document.querySelector("dialog[open]")) {
        event.preventDefault();
        setMenuOpen(false);
        setPaletteOpen(true);
        return;
      }
      if (event.key === "Escape" && menuOpen) {
        setMenuOpen(false);
        return;
      }
      const target = event.target as HTMLElement | null;
      const typing = Boolean(target && /INPUT|TEXTAREA|SELECT/.test(target.tagName)) || Boolean(document.querySelector("dialog[open]"));
      if (typing || event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.key === "[") {
        event.preventDefault();
        setRailCollapsed(prev => !prev);
        return;
      }
      const key = event.key.toLowerCase();
      if (gPending.current) {
        gPending.current = false;
        const map: Record<string, string> = { o: "/", c: "/connect", m: "/models", p: "/mcps", k: "/keys", u: "/usage", l: "/logs", s: "/settings" };
        if (map[key]) navigate(map[key]);
      } else if (key === "g") {
        gPending.current = true;
        window.setTimeout(() => { gPending.current = false; }, 900);
      }
    }
    window.addEventListener("keydown", shortcuts);
    return () => window.removeEventListener("keydown", shortcuts);
  }, [menuOpen, navigate]);

  useEffect(() => {
    const state = location.state as { search?: boolean } | null;
    if (location.pathname === "/logs" && state?.search) {
      document.getElementById("log-search")?.focus();
      navigate(location.pathname + location.search, { replace: true });
    }
  }, [location.pathname, location.search, location.state, navigate]);

  const shortcutLabel = /Mac/.test(navigator.platform) ? "⌘K" : "Ctrl K";

  const nav = (
    <>
      <div className="brand-row">
        <div className="brand-head">
          <Link className="brand-link" to="/" aria-label="OpenLynx" onClick={() => setMenuOpen(false)}>
            <OpenLynxWordmark collapsed={railCollapsed && !menuOpen} />
          </Link>
          {version.data && <span className="brand-badge" title={version.data.version}>v{version.data.version}</span>}
        </div>
        <button
          type="button"
          className="kbd-pill"
          tabIndex={railCollapsed && !menuOpen ? -1 : undefined}
          aria-label={c.commandPalette}
          title={c.commandPalette}
          onClick={() => setPaletteOpen(true)}
        >
          {shortcutLabel}
        </button>
      </div>

      <nav aria-label={c.menu}>
        <NavLink to="/" end onClick={() => setMenuOpen(false)} title={`${c.overview} (G O)`}>
          <House /><span className="nav-text">{c.overview}</span>
        </NavLink>
        <NavLink to="/connect" onClick={() => setMenuOpen(false)} title={`${c.connectNav} (G C)`}>
          <Cable /><span className="nav-text">{c.connectNav}</span>
        </NavLink>

        <div className="nav-label">{c.resourcesGroup}</div>
        <div className="nav-row">
          <NavLink to="/models" onClick={() => setMenuOpen(false)} title={`${c.models} (G M)`}>
            <Grid2X2 /><span className="nav-text">{c.models}</span>
          </NavLink>
          {modelsQuery.data !== undefined && (
            <span className="nav-count num" aria-hidden="true">{modelsQuery.data.length}</span>
          )}
        </div>
        <div className="nav-row">
          <NavLink to="/mcps" onClick={() => setMenuOpen(false)} title="MCP (G P)">
            <Plug /><span className="nav-text">MCP</span>
          </NavLink>
          {mcpsQuery.data !== undefined && (
            <span className="nav-count num" aria-hidden="true">{mcpsQuery.data.length}</span>
          )}
        </div>
        <div className="nav-row">
          <NavLink to="/keys" onClick={() => setMenuOpen(false)} title={`${c.keys} (G K)`}>
            <KeyRound /><span className="nav-text">{c.keys}</span>
          </NavLink>
          {keysQuery.data !== undefined && (
            <span className="nav-count num" aria-hidden="true">{keysQuery.data.length}</span>
          )}
        </div>

        <div className="nav-label">{c.activityGroup}</div>
        <NavLink to="/usage" onClick={() => setMenuOpen(false)} title={`${c.usageNav} (G U)`}>
          <BarChart3 /><span className="nav-text">{c.usageNav}</span>
        </NavLink>
        <NavLink to="/logs" onClick={() => setMenuOpen(false)} title={`${c.logs} (G L)`}>
          <FileText /><span className="nav-text">{c.logs}</span>
        </NavLink>

        <div className="nav-spacer" />

        <NavLink to="/settings" onClick={() => setMenuOpen(false)} title={`${c.settings} (G S)`}>
          <Settings2 /><span className="nav-text">{c.settings}</span>
        </NavLink>
      </nav>

      <div className="rail-foot">
        <div className="rail-controls">
          {language}
          <div className="rail-actions">
            <a
              className="icon-button sm"
              href="https://github.com/lemconn/openlynx"
              target="_blank"
              rel="noreferrer"
              aria-label="GitHub"
              title="GitHub"
            >
              <svg viewBox="0 0 24 24" aria-hidden="true" fill="currentColor">
                <path d="M12 0c6.63 0 12 5.276 12 11.79-.001 5.067-3.29 9.567-8.175 11.187-.6.118-.825-.25-.825-.56 0-.398.015-1.665.015-3.242 0-1.105-.375-1.813-.81-2.181 2.67-.295 5.475-1.297 5.475-5.822 0-1.297-.465-2.344-1.23-3.169.12-.295.54-1.503-.12-3.125 0 0-1.005-.324-3.3 1.209a11.32 11.32 0 00-3-.398c-1.02 0-2.04.133-3 .398-2.295-1.518-3.3-1.209-3.3-1.209-.66 1.622-.24 2.83-.12 3.125-.765.825-1.23 1.887-1.23 3.169 0 4.51 2.79 5.527 5.46 5.822-.345.294-.66.81-.765 1.577-.69.31-2.415.81-3.495-.973-.225-.354-.9-1.223-1.845-1.209-1.005.015-.405.56.015.781.51.28 1.095 1.327 1.23 1.666.24.663 1.02 1.93 4.035 1.385 0 .988.015 1.916.015 2.196 0 .31-.225.664-.825.56C3.303 21.374-.003 16.867 0 11.791 0 5.276 5.37 0 12 0z" />
              </svg>
            </a>
            <button
              className="icon-button sm"
              type="button"
              aria-label={c.toggleTheme}
              title={c.toggleTheme}
              onClick={toggleTheme}
            >
              {resolvedTheme === "dark" ? <Sun /> : <Moon />}
            </button>
            {session.authenticated && (
              <button
                className="icon-button sm signout-btn"
                type="button"
                aria-label={c.signOut}
                title={c.signOut}
                disabled={logoutState === "busy"}
                onClick={() => void logout()}
              >
                <LogOut />
              </button>
            )}
            <button
              className="icon-button sm sidebar-toggle"
              type="button"
              aria-label={c.toggleSidebar}
              aria-expanded={!railCollapsed}
              title={`${c.toggleSidebar} ([)`}
              onClick={() => setRailCollapsed(prev => !prev)}
            >
              {railCollapsed ? <PanelLeftOpen /> : <PanelLeftClose />}
            </button>
          </div>
        </div>
        {logoutState === "failed" && <p className="form-error" role="alert">{c.signOutFailed}</p>}
      </div>
    </>
  );

  return (
    <div className={"app" + (menuOpen ? " nav-open" : "") + (railCollapsed ? " rail-collapsed" : "")}>
      {menuOpen && <button className="nav-shade" aria-label={c.close} onClick={() => setMenuOpen(false)} />}
      <aside ref={sidebar} id="sidebar">{nav}</aside>
      <div className="main-shell" inert={menuOpen}>
        <div className="mobile-bar">
          <button
            ref={menuButton}
            className="icon-button mobile-toggle"
            aria-label={c.menu}
            aria-controls="sidebar"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen(!menuOpen)}
          >
            <Menu />
          </button>
          <span className="mobile-title">OpenLynx</span>
          <button
            type="button"
            className="kbd-pill"
            aria-label={c.commandPalette}
            onClick={() => setPaletteOpen(true)}
          >
            {shortcutLabel}
          </button>
        </div>
        <main key={location.pathname}>
          <Routes>
            <Route index element={<Overview c={c} locale={locale} />} />
            <Route path="connect" element={<Connect c={c} />} />
            <Route path="models" element={<ModelsPage c={c} />} />
            <Route path="models/providers" element={<ProvidersPage c={c} />} />
            <Route path="mcps" element={<McpsPage c={c} />} />
            <Route path="keys" element={<KeysPage c={c} />} />
            <Route path="usage" element={<UsagePage c={c} locale={locale} />} />
            <Route path="logs" element={<Logs c={c} locale={locale} />} />
            <Route
              path="settings"
              element={(
                <Settings
                  c={c}
                  passwordSet={session.password_set}
                  onPasswordChanged={endSession}
                  themeMode={themeMode}
                  setThemeMode={setThemeMode}
                />
              )}
            />
          </Routes>
        </main>
      </div>
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        c={c}
        resolvedTheme={resolvedTheme}
        toggleTheme={toggleTheme}
        railCollapsed={railCollapsed}
        toggleSidebar={() => setRailCollapsed(prev => !prev)}
      />
    </div>
  );
}

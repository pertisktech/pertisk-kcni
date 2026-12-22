import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { Moon, Sun } from "lucide-react";
import { Button } from "@/components/ui/button";
import { site } from "@/config/site";

export type Theme = "dark" | "light";
const ThemeContext = createContext<{ theme: Theme; toggle: () => void }>({
  theme: "dark",
  toggle: () => {},
});

function readSaved(): Theme {
  try {
    return localStorage.getItem(site.appearanceKey) === "light" ? "light" : "dark";
  } catch {
    return "dark";
  }
}

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setTheme] = useState<Theme>(readSaved);
  useEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
    document.documentElement.classList.toggle("light", theme === "light");
  }, [theme]);
  const toggle = () => {
    const next = theme === "dark" ? "light" : "dark";
    setTheme(next);
    try {
      localStorage.setItem(site.appearanceKey, next);
    } catch {
      /* Appearance still works without persistence. */
    }
  };
  return <ThemeContext.Provider value={{ theme, toggle }}>{children}</ThemeContext.Provider>;
}

// eslint-disable-next-line react-refresh/only-export-components -- context hook
export function useTheme(): Theme {
  return useContext(ThemeContext).theme;
}

export function ThemeToggle() {
  const { theme, toggle } = useContext(ThemeContext);
  const label = `Switch to ${theme === "dark" ? "light" : "dark"} mode`;
  return (
    <Button variant="ghost" size="icon" onClick={toggle} title={label} aria-label={label}>
      {theme === "dark" ? <Sun /> : <Moon />}
    </Button>
  );
}

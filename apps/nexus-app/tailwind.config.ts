import type { Config } from "tailwindcss";

const config: Config = {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        nexus: {
          bg: "#09090B",
          surface: "rgba(24, 24, 27, 0.65)",
          border: "rgba(255, 255, 255, 0.08)",
          lan: "#06B6D4",
          wan: "#8B5CF6",
          success: "#10B981",
          warning: "#F59E0B",
          danger: "#EF4444",
        },
      },
      fontFamily: {
        sans: ["Inter", "system-ui", "-apple-system", "sans-serif"],
        mono: ["JetBrains Mono", "Fira Code", "ui-monospace", "monospace"],
      },
      boxShadow: {
        "glow-lan": "0 0 24px -4px rgba(6, 182, 212, 0.35)",
        "glow-wan": "0 0 24px -4px rgba(139, 92, 246, 0.35)",
      },
    },
  },
  plugins: [],
};

export default config;

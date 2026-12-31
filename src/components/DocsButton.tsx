import { openUrl } from "@tauri-apps/plugin-opener";
import { BookOpen } from "lucide-react";
import { useLocation } from "react-router";
import { docsUrl } from "../lib/docs";
import { useT } from "../lib/i18n";
import { IconButton } from "./ui";

/** Opens the docs page for the screen you're on. It sits in each page's header actions, after Refresh. */
export function DocsButton() {
  const t = useT();
  const { pathname } = useLocation();
  return <IconButton label={t("pageDocs.label", "Docs for this page")} icon={BookOpen} onPress={() => void openUrl(docsUrl(pathname))} />;
}

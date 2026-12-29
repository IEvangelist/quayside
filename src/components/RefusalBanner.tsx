import { ShieldBan } from "lucide-react";
import type { ReactNode } from "react";
import { useNavigate } from "react-router";
import { useT } from "../lib/i18n";
import type { Refusal } from "../lib/org";
import { Banner, Button } from "./ui";

/** Why Explore or the Run dialog won't fetch an image: the organization's reason, and the way to the whole list. */
export function RefusalBanner({ refusal, children }: { refusal: Refusal; children?: ReactNode }) {
  const t = useT();
  const navigate = useNavigate();
  return (
    <Banner
      tone="warn"
      icon={ShieldBan}
      title={refusal.message}
      actions={
        <Button size="sm" variant="quiet" onPress={() => navigate("/settings?section=organization")}>
          {t("refusalBanner.allowed", "See Allowed Registries")}
        </Button>
      }
    >
      {children}
    </Banner>
  );
}

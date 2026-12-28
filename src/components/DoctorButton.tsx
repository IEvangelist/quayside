import { Stethoscope } from "lucide-react";
import { useNavigate } from "react-router";
import { doctorHref, isNetworkError } from "../lib/doctorLinks";
import { Button } from "./ui";

/**
 * Run Network Doctor, for an error the way out can explain (a timeout, a name that doesn't
 * resolve, a refused connection, a proxy or a certificate). Nothing for anything else.
 */
export function RunDoctorButton({ target, message }: { target: string | null; message: string | null | undefined }) {
  const navigate = useNavigate();
  if (!target || !isNetworkError(message)) return null;
  return (
    <Button size="sm" icon={Stethoscope} onPress={() => navigate(doctorHref({ target, run: true }))}>
      Run Network Doctor
    </Button>
  );
}

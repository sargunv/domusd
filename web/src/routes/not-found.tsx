import { Link } from "@tanstack/react-router";
import { Compass } from "lucide-react";

import { Empty } from "../ui/state";

export function NotFound() {
  return (
    <Empty
      icon={<Compass />}
      title="This page doesn't exist"
      action={
        <Link
          to="/"
          className="text-sm font-medium text-signal hover:underline"
        >
          Go to Home
        </Link>
      }
    >
      Check the address, or pick a section from the navigation.
    </Empty>
  );
}

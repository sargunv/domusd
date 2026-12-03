import { Link } from "@tanstack/react-router";
import { Compass } from "lucide-react";

import { Empty } from "../ui/state";

export function NotFound() {
  return (
    <div className="px-3 md:px-4">
      <Empty
        icon={<Compass />}
        title="This page doesn't exist"
        action={
          <Link
            to="/"
            className="text-[13px] font-medium text-focus hover:underline"
          >
            Go to Home
          </Link>
        }
      >
        Check the address, or pick a section from the navigation.
      </Empty>
    </div>
  );
}

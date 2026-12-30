import { useId } from "react";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";

export type AdvancedStatsCategoryId =
  | "overview"
  | "openings"
  | "tactics"
  | "strategy"
  | "endgames"
  | "time"
  | "brilliant";

export function CategoryIcon({
  id,
  size = 20,
}: {
  id: AdvancedStatsCategoryId;
  size?: number;
}) {
  const uid = useId().replace(/:/g, "");

  if (id === "brilliant") {
    return <MoveClassBadge classification="brilliant" size={size} withTooltip={false} />;
  }

  switch (id) {
    case "overview": {
      const gMain = `cat-ov-main-${uid}`;
      const gAcc = `cat-ov-acc-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gMain} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#9bb0ff" />
              <stop offset="100%" stopColor="#5c7cfa" />
            </linearGradient>
            <linearGradient id={gAcc} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#63e6be" />
              <stop offset="100%" stopColor="#12b886" />
            </linearGradient>
          </defs>
          <rect x="3" y="3" width="9.8" height="9.8" rx="2.6" fill={`url(#${gMain})`} />
          <rect x="15.2" y="3" width="9.8" height="9.8" rx="2.6" fill={`url(#${gAcc})`} />
          <rect x="3" y="15.2" width="9.8" height="9.8" rx="2.6" fill={`url(#${gMain})`} />
          <rect x="15.2" y="15.2" width="9.8" height="9.8" rx="2.6" fill={`url(#${gMain})`} opacity="0.82" />
        </svg>
      );
    }

    case "openings": {
      const gCover = `cat-op-cov-${uid}`;
      const gSpine = `cat-op-sp-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gCover} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#f2ba82" />
              <stop offset="100%" stopColor="#a86834" />
            </linearGradient>
            <linearGradient id={gSpine} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#8f5426" />
              <stop offset="100%" stopColor="#5e3414" />
            </linearGradient>
          </defs>
          {/* Back cover base */}
          <path
            d="M5.5 5.2 C5.5 3.9 6.6 3 7.9 3 H21.5 C22.3 3 23 3.7 23 4.5 V22.5 C23 23.9 21.9 25 20.5 25 H7.8 C6.5 25 5.5 24 5.5 22.7 Z"
            fill={`url(#${gSpine})`}
          />
          {/* Front cover */}
          <path
            d="M7.6 3 H21.4 C22.3 3 23 3.7 23 4.6 V19.6 H8.3 C6.9 19.6 5.8 20.5 5.6 21.8 V5.2 C5.6 4 6.5 3 7.6 3 Z"
            fill={`url(#${gCover})`}
          />
          {/* Cream pages block */}
          <path
            d="M8.2 19.8 H22.2 V23.3 H8.2 C7.2 23.3 6.5 22.5 6.5 21.55 C6.5 20.6 7.2 19.8 8.2 19.8 Z"
            fill="#fff4e6"
          />
          <line x1="8.6" y1="21.55" x2="21.8" y2="21.55" stroke="#d9c3ab" strokeWidth="0.9" />
          {/* Bookmark ribbon */}
          <path d="M16.5 19.8 V25.6 L18.3 24.3 L20.1 25.6 V19.8 Z" fill="#fa5252" />
          {/* Cover accent crease */}
          <line x1="8.6" y1="4.2" x2="8.6" y2="18.6" stroke="rgba(255,255,255,0.28)" strokeWidth="1.1" />
        </svg>
      );
    }

    case "tactics": {
      const gRing = `cat-tac-ring-${uid}`;
      const gDart = `cat-tac-dart-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gRing} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#ff7878" />
              <stop offset="100%" stopColor="#c92a2a" />
            </linearGradient>
            <linearGradient id={gDart} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#74c0fc" />
              <stop offset="100%" stopColor="#1971c2" />
            </linearGradient>
          </defs>
          <circle cx="13.2" cy="14.8" r="10.8" fill={`url(#${gRing})`} />
          <circle cx="13.2" cy="14.8" r="7.2" fill="#f8f9fa" />
          <circle cx="13.2" cy="14.8" r="3.7" fill={`url(#${gRing})`} />
          {/* Dart shaft & flights hitting bullseye */}
          <path
            d="M13.2 14.8 L22.2 5.8"
            stroke="#dee2e6"
            strokeWidth="2.1"
            strokeLinecap="round"
          />
          <path
            d="M19.2 8.8 L20.2 4.0 L24.5 3.2 L23.4 7.7 Z"
            fill={`url(#${gDart})`}
          />
          <path
            d="M19.2 8.8 L24.0 7.8 L24.8 3.5 L20.3 4.6 Z"
            fill="#4dabf7"
            opacity="0.85"
          />
          <circle cx="13.2" cy="14.8" r="1.35" fill="#ffffff" />
        </svg>
      );
    }

    case "strategy": {
      const gBody = `cat-str-body-${uid}`;
      const gBase = `cat-str-base-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gBody} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#ffffff" />
              <stop offset="100%" stopColor="#adb5bd" />
            </linearGradient>
            <linearGradient id={gBase} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#ced4da" />
              <stop offset="100%" stopColor="#6c757d" />
            </linearGradient>
          </defs>
          {/* Chess Knight head & neck */}
          <path
            d="M8.8 21.2 C9.0 17.5 11.4 15.4 12.8 14.0 L9.6 15.1 C8.3 15.5 7.0 14.7 6.8 13.5 C6.6 12.4 7.4 11.2 8.6 10.2 L12.0 7.2 L11.5 4.3 L14.4 5.6 C17.8 5.4 20.6 7.8 21.1 11.8 C21.5 15.0 20.4 18.4 19.6 21.2 Z"
            fill={`url(#${gBody})`}
            stroke="#495057"
            strokeWidth="0.9"
            strokeLinejoin="round"
          />
          <circle cx="12.2" cy="9.4" r="1.05" fill="#343a40" />
          {/* Pedestal base */}
          <rect
            x="6.6"
            y="21.2"
            width="14.8"
            height="3.6"
            rx="1.6"
            fill={`url(#${gBase})`}
            stroke="#495057"
            strokeWidth="0.8"
          />
        </svg>
      );
    }

    case "endgames": {
      const gKing = `cat-end-king-${uid}`;
      const gPawn = `cat-end-pawn-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gKing} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#69db7c" />
              <stop offset="100%" stopColor="#2b8a3e" />
            </linearGradient>
            <linearGradient id={gPawn} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="#ffffff" />
              <stop offset="100%" stopColor="#adb5bd" />
            </linearGradient>
          </defs>
          {/* Back crowned King silhouette */}
          <path
            d="M11.2 2.4 V6.2 M9.3 4.3 H13.1"
            stroke="#69db7c"
            strokeWidth="2.0"
            strokeLinecap="round"
          />
          <path
            d="M6.8 21.5 L8.0 11.2 C6.4 9.8 6.8 7.2 8.9 7.2 C9.9 7.2 10.7 7.8 11.2 8.6 C11.7 7.8 12.5 7.2 13.5 7.2 C15.6 7.2 16.0 9.8 14.4 11.2 L15.6 21.5 Z"
            fill={`url(#${gKing})`}
          />
          <rect x="5.6" y="21.2" width="11.2" height="3.0" rx="1.3" fill="#2b8a3e" />
          {/* Foreground sculpted Pawn */}
          <g style={{ filter: "drop-shadow(0 1px 2px rgba(0,0,0,0.4))" }}>
            <circle cx="18.2" cy="12.2" r="3.2" fill={`url(#${gPawn})`} />
            <path
              d="M15.6 15.6 H20.8 C20.3 17.8 21.4 20.2 22.3 22.0 H14.1 C15.0 20.2 16.1 17.8 15.6 15.6 Z"
              fill={`url(#${gPawn})`}
            />
            <rect x="13.2" y="22.0" width="10.0" height="3.0" rx="1.3" fill="#ced4da" />
          </g>
        </svg>
      );
    }

    case "time": {
      const gCap = `cat-tm-cap-${uid}`;
      const gSand = `cat-tm-sand-${uid}`;
      const gGlass = `cat-tm-glass-${uid}`;
      return (
        <svg
          viewBox="0 0 28 28"
          width={size}
          height={size}
          style={{ display: "block", flex: "0 0 auto" }}
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gCap} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#d0ebff" />
              <stop offset="100%" stopColor="#4dabf7" />
            </linearGradient>
            <linearGradient id={gSand} x1="0%" y1="0%" x2="0%" y2="100%">
              <stop offset="0%" stopColor="#ffe066" />
              <stop offset="100%" stopColor="#f08c00" />
            </linearGradient>
            <linearGradient id={gGlass} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="rgba(116, 192, 252, 0.36)" />
              <stop offset="100%" stopColor="rgba(21, 170, 191, 0.22)" />
            </linearGradient>
          </defs>
          {/* Glass bulbs */}
          <path
            d="M7.8 5.2 H20.2 V7.4 C20.2 10.6 16.5 12.6 15.2 14.0 C16.5 15.4 20.2 17.4 20.2 20.6 V22.8 H7.8 V20.6 C7.8 17.4 11.5 15.4 12.8 14.0 C11.5 12.6 7.8 10.6 7.8 7.4 Z"
            fill={`url(#${gGlass})`}
            stroke="#74c0fc"
            strokeWidth="1.35"
            strokeLinejoin="round"
          />
          {/* Top draining sand + stream + bottom sand mound */}
          <path d="M9.7 8.4 H18.3 C17.6 10.6 15.5 12.1 14 13.0 C12.5 12.1 10.4 10.6 9.7 8.4 Z" fill={`url(#${gSand})`} />
          <line x1="14" y1="13.2" x2="14" y2="19.5" stroke="#ffd43b" strokeWidth="1.3" strokeLinecap="round" />
          <path d="M9.2 22.2 C10.0 19.6 12.1 18.4 14 18.4 C15.9 18.4 18.0 19.6 18.8 22.2 Z" fill={`url(#${gSand})`} />
          {/* Top & bottom caps */}
          <rect x="6.0" y="3.0" width="16.0" height="2.6" rx="1.3" fill={`url(#${gCap})`} />
          <rect x="6.0" y="22.4" width="16.0" height="2.6" rx="1.3" fill={`url(#${gCap})`} />
        </svg>
      );
    }
  }
}

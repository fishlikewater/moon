import { useEffect } from "react";
import { useNavigate } from "react-router-dom";
import { UNAUTHORIZED_EVENT } from "../api/client";
import { isDesktopShell } from "../desktopShell";

/**
 * 认证失效时把浏览器带回配对页；桌面端持有本机令牌，不参与重定向。
 */
export default function UnauthorizedRedirect() {
  const navigate = useNavigate();
  useEffect(() => {
    if (isDesktopShell()) {
      return;
    }
    const handler = () => navigate("/pair");
    window.addEventListener(UNAUTHORIZED_EVENT, handler);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, handler);
  }, [navigate]);
  return null;
}

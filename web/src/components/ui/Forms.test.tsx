// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Field } from "./Field";
import { Input } from "./Input";
import { Select } from "./Select";

afterEach(cleanup);

describe("Form primitives", () => {
  it("Input merges class and forwards change", () => {
    const onChange = vi.fn();
    render(
      <Input
        aria-label="名称"
        className="extra"
        value="a"
        onChange={onChange}
      />,
    );

    const input = screen.getByLabelText("名称") as HTMLInputElement;
    expect(input.className).toContain("input");
    expect(input.className).toContain("extra");
    fireEvent.change(input, { target: { value: "b" } });
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("Field links label, hint and error to the control", () => {
    render(
      <Field label="名称" htmlFor="name" hint="必填" error="不能为空">
        <Input id="name" />
      </Field>,
    );

    const input = screen.getByLabelText("名称") as HTMLInputElement;
    expect(input.getAttribute("aria-describedby")).toBe("name-hint name-error");
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByText("必填").id).toBe("name-hint");
    expect(screen.getByRole("alert").textContent).toBe("不能为空");
  });

  it("Select renders options and forwards change", () => {
    const onChange = vi.fn();
    render(
      <Select aria-label="模式" value="auto" onChange={onChange}>
        <option value="auto">自动</option>
        <option value="plan">计划</option>
      </Select>,
    );

    const select = screen.getByLabelText("模式") as HTMLSelectElement;
    expect(select.className).toContain("input");
    expect(select.options).toHaveLength(2);
    fireEvent.change(select, { target: { value: "plan" } });
    expect(onChange).toHaveBeenCalledTimes(1);
  });
});

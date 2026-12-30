// @vitest-environment happy-dom

import { enableAutoUnmount, flushPromises, shallowMount } from "@vue/test-utils";
import { defineComponent, h, nextTick } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Settings } from "@/schemas/appData";
import { getNextCycleDate, upsertSubscription } from "@/services/subscriptionsClient";
import AppDatePicker from "@/components/ui/AppDatePicker.vue";
import AppInput from "@/components/ui/AppInput.vue";
import SubscriptionForm from "./SubscriptionForm.vue";

vi.mock("vue-i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));

vi.mock("@/services/subscriptionsClient", () => ({
  getNextCycleDate: vi.fn(),
  upsertSubscription: vi.fn(),
}));

const calculateNextPayment = vi.mocked(getNextCycleDate);
const saveSubscription = vi.mocked(upsertSubscription);

enableAutoUnmount(afterEach);

beforeEach(() => {
  vi.resetAllMocks();
  vi.setSystemTime(new Date(2026, 0, 30, 12));
});

afterEach(() => vi.useRealTimers());

function openForm() {
  return shallowMount(SubscriptionForm, {
    props: {
      show: true,
      lookupData: {
        settings: { mainCurrencyId: "USD" } as Settings,
        currencies: [],
        paymentMethods: [],
        household: [],
        categories: [],
        tags: [],
      },
    },
    global: {
      stubs: {
        Modal: defineComponent({
          setup: (_, { slots }) => () => h("div", [slots.default?.(), slots.footer?.()]),
        }),
      },
    },
  });
}

describe("SubscriptionForm renewal date", () => {
  it("loads the next renewal on open and recalculates when the frequency changes", async () => {
    calculateNextPayment.mockResolvedValueOnce("2026-02-28").mockResolvedValueOnce("2026-03-30");
    const wrapper = openForm();
    const [, nextPayment] = wrapper.findAllComponents(AppDatePicker);
    const frequency = wrapper.findAllComponents(AppInput).find((input) => input.props("label") === "frequency")!;

    await flushPromises();
    expect(calculateNextPayment).toHaveBeenNthCalledWith(1, "2026-01-30", 3, 1, "2026-01-30");
    expect(nextPayment.props("modelValue")).toBe("2026-02-28");

    frequency.vm.$emit("update:modelValue", 2);
    await flushPromises();
    expect(calculateNextPayment).toHaveBeenNthCalledWith(2, "2026-01-30", 3, 2, "2026-01-30");
    expect(nextPayment.props("modelValue")).toBe("2026-03-30");
  });

  it("saves the manual date even when a previous calculation resolves later", async () => {
    let resolveCalculation!: (date: string) => void;
    calculateNextPayment.mockReturnValueOnce(new Promise((resolve) => { resolveCalculation = resolve; }));
    saveSubscription.mockResolvedValue(undefined);
    const wrapper = openForm();
    const [startDate, nextPayment] = wrapper.findAllComponents(AppDatePicker);
    const name = wrapper.findAllComponents(AppInput).find((input) => input.props("placeholder") === "subscription_name")!;
    const save = wrapper.get<HTMLButtonElement>('button[type="submit"]');

    name.vm.$emit("update:modelValue", "Example subscription");
    expect(save.element.disabled).toBe(true);
    await wrapper.get("form").trigger("submit");
    expect(saveSubscription).not.toHaveBeenCalled();

    nextPayment.vm.$emit("update:modelValue", "2026-02-25");
    startDate.vm.$emit("update:modelValue", "2026-01-31");
    await nextTick();
    expect(save.element.disabled).toBe(false);

    resolveCalculation("2026-02-28");
    await flushPromises();
    expect(calculateNextPayment).toHaveBeenCalledTimes(1);
    expect(nextPayment.props("modelValue")).toBe("2026-02-25");

    await wrapper.get("form").trigger("submit");
    expect(saveSubscription).toHaveBeenCalledWith(expect.objectContaining({
      startDate: "2026-01-31",
      nextPayment: "2026-02-25",
    }));
  });
});

using UnityEngine;

namespace Duckium
{
    internal sealed class ScrollEaser
    {
        private const float SCROLL_PER_NOTCH = 0.1f;
        private const float SCROLL_SPEED = 14f;
        private const float MAX_PENDING_NOTCHES = 2f;

        private float _pendingPixels;
        private float _leftoverPixels;

        public int NextPixels(float notches, float pageHeight, bool easing, float deltaTime)
        {
            if (!easing)
            {
                return DirectPixels(notches, pageHeight);
            }

            if (notches != 0f)
            {
                if (Mathf.Sign(notches) != Mathf.Sign(_pendingPixels))
                {
                    _pendingPixels = 0f;
                    _leftoverPixels = 0f;
                }
                _pendingPixels += notches * SCROLL_PER_NOTCH * pageHeight;
                float maxPending = MAX_PENDING_NOTCHES * SCROLL_PER_NOTCH * pageHeight;
                _pendingPixels = Mathf.Clamp(_pendingPixels, -maxPending, maxPending);
            }

            if (Mathf.Abs(_pendingPixels) < 0.5f)
            {
                _pendingPixels = 0f;
                return 0;
            }

            float share = 1f - Mathf.Exp(-SCROLL_SPEED * deltaTime);
            float step = _pendingPixels * share;
            if (Mathf.Abs(step) < 1f)
            {
                step = Mathf.Sign(_pendingPixels) * Mathf.Min(1f, Mathf.Abs(_pendingPixels));
            }
            _pendingPixels -= step;

            float total = step + _leftoverPixels;
            int whole = (int)total;
            _leftoverPixels = total - whole;
            return whole;
        }

        private int DirectPixels(float notches, float pageHeight)
        {
            _pendingPixels = 0f;
            if (notches == 0f)
            {
                return 0;
            }

            float total = notches * SCROLL_PER_NOTCH * pageHeight + _leftoverPixels;
            int whole = (int)total;
            _leftoverPixels = total - whole;
            return whole;
        }
    }
}

/* Move through the shelf quickly, then settle on the suggested record. */
function animateRecordSpin(start, end, onPosition, onFinish) {
    const distance = Math.abs(end - start);
    const direction = Math.sign(end - start);
    const visibleDistance = Math.min(distance, 14);
    const skipped = distance - visibleDistance;
    const duration = Math.min(1050, 400 + visibleDistance * 50);
    const startedAt = performance.now();

    let frame = requestAnimationFrame(animate);
    function animate(now) {
        const progress = Math.max(0, Math.min(1, (now - startedAt) / duration));
        if (progress === 1) {
            onFinish();
            return;
        }

        const travelled = visibleDistance * (1 - (1 - progress) ** 3);
        // Skip the middle of long jumps at peak speed to limit cover loads.
        const offset = travelled + (travelled >= 4 ? skipped : 0);
        onPosition(start + direction * offset);
        frame = requestAnimationFrame(animate);
    }

    return () => cancelAnimationFrame(frame);
}
